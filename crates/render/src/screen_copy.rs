//! (v438) « Vise 175 FPS au plus bas » : les images de la vidéo des écrans envoyées à la carte
//! par sa file de copie (DirectX 12), à côté de ses images au lieu d'entre elles.
//!
//! Une image de la vidéo (1280 × 720, 3,6 Mo) envoyée par `queue.write_texture` prenait ~3 ms à
//! la carte du jeu, entre deux images, sur la file qui dessine (trace du 30 novembre, sur scène :
//! « données envoyées » 3,35 ms au lieu de 0,36 pour les images qui en avaient une, 48 fois par
//! seconde, et 96 % des images du 1 % le plus lent juste après). Les trois façons de faire de
//! wgpu (`write_texture`, un tampon en mémoire vidéo puis la texture, des tampons d'envoi gardés)
//! coûtaient pareil : c'est le passage par le bus, pas la façon de le demander.
//!
//! Ici, la copie part sur la file de copie de la carte (`D3D12_COMMAND_LIST_TYPE_COPY`), qui
//! travaille pendant que l'autre dessine, vers une seconde texture : quand la copie est finie,
//! les deux textures échangent leur place (l'écran montre la nouvelle image à l'image suivante du
//! jeu). Mêmes pixels, même texture vue par les shaders. Une nouvelle image de la vidéo qui
//! arrive pendant une copie attend la fin de celle-ci (elle est reprise à l'image suivante).
//!
//! Synchronisation :
//! - la copie vers la texture cachée attend (sur la carte) que la file qui dessine ait fini les
//!   images qui la montraient encore (`shown_done`, signalé à chaque échange) ;
//! - la file qui dessine attend (sur la carte, déjà fait en pratique) la fin de la copie avant
//!   la première image qui montre la nouvelle texture (`copied`).
//!
//! Les textures sont à accès simultané (`D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS`) : leur
//! état revient à « commun » à la fin de chaque envoi de commandes, comme l'attend la file de
//! copie, quel que soit l'état où wgpu les a mises pour les lire.
//!
//! (v439) La recopie de l'image dans le tampon d'envoi (3,6 Mo vers une mémoire qui ne passe pas
//! par le cache du processeur, ~0,5 ms) et l'envoi des commandes de copie se font sur un fil à part
//! (« écrans : envoi à la carte »), un par écran : le fil des images ne fait plus que lui passer
//! l'image (partagée, sans copie). Trace du 30 novembre (v438), sur scène : une image du jeu qui
//! prenait une image de la vidéo demandait 1,4 ms de plus au processeur (4,1 au lieu de 2,6), assez
//! pour que la carte l'attende (« données envoyées » 2,3 ms au lieu de 0,4) : la moitié des images
//! du 1 % le plus lent. Mêmes pixels, même moment où l'écran les montre.

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

/// La file de copie de la carte, partagée par les écrans, et ce qu'il faut pour s'en servir.
pub(crate) struct CopyQueue {
    dev: ID3D12Device,
    queue: ID3D12CommandQueue,
    /// La file qui dessine (celle de wgpu).
    direct: ID3D12CommandQueue,
}

impl CopyQueue {
    /// Rien si la carte n'est pas sous DirectX 12, ou si la file ne se crée pas (on garde alors
    /// `write_texture`).
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        // SAFETY : objets de wgpu-hal seulement lus (le périphérique et sa file).
        let (dev, direct) = unsafe {
            device.as_hal::<wgpu::hal::api::Dx12, _, _>(|d| {
                d.map(|d| (d.raw_device().clone(), d.raw_queue().clone()))
            })
        }?;
        // SAFETY : création documentée, structure à sa taille.
        let queue = unsafe {
            dev.CreateCommandQueue::<ID3D12CommandQueue>(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_COPY,
                Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
                Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
                NodeMask: 0,
            })
        };
        match queue {
            Ok(queue) => Some(Self { dev, queue, direct }),
            Err(e) => {
                log::warn!("écrans : file de copie impossible ({e}), envoi comme avant");
                None
            }
        }
    }
}

/// (v439) Une image à recopier puis à envoyer par la file de copie (voir `Copier::run`).
struct Job {
    /// L'image (BGRA, `width * height * 4` octets au moins), partagée avec le jeu.
    pixels: std::sync::Arc<Vec<u8>>,
    /// La texture cachée, qui reçoit la copie.
    back: usize,
    /// La copie attend que `shown_done` ait atteint cette valeur (la file qui dessine a fini
    /// les images qui montraient encore la texture cachée).
    shown_value: u64,
    /// Valeur de `copied` signalée à la fin de la copie.
    copy_value: u64,
}

/// (v439) Ce dont se sert le fil d'envoi d'un écran, et lui seul : le tampon d'envoi ouvert, la
/// liste de commandes de copie et son allocateur.
struct Copier {
    queue: ID3D12CommandQueue,
    alloc: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    copied: ID3D12Fence,
    shown_done: ID3D12Fence,
    upload: ID3D12Resource,
    mapped: *mut u8,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    raw: [ID3D12Resource; 2],
    width: u32,
    height: u32,
    /// Dernière valeur de `copied` demandée (à attendre avant de rendre le tampon).
    last: u64,
}

// SAFETY : les objets de DirectX 12 sont utilisables depuis n'importe quel fil ; le tampon ouvert
// (`mapped`) n'est écrit que par ce fil.
unsafe impl Send for Copier {}

impl Copier {
    /// Le fil d'envoi : chaque image reçue est recopiée dans le tampon d'envoi puis copiée vers
    /// la texture cachée par la file de copie. Une copie ratée (ce qui n'arrive qu'à une carte
    /// perdue) est dite à `failed`, et sa valeur posée par le processeur : rien ne l'attend
    /// pour rien. À la fermeture (le jeu a lâché l'écran), la dernière copie est attendue avant
    /// de rendre le tampon.
    fn run(mut self, jobs: std::sync::mpsc::Receiver<Job>, failed: &std::sync::atomic::AtomicBool) {
        for job in jobs {
            // SAFETY : une seule copie à la fois (le jeu attend la fin de la précédente avant
            // d'en demander une autre, `AsyncUpload::poll`) : le tampon, la liste et son
            // allocateur sont libres.
            let ok = unsafe { self.copy(&job) };
            self.last = job.copy_value;
            drop(job.pixels);
            if !ok {
                failed.store(true, std::sync::atomic::Ordering::Release);
                // SAFETY : valeur posée par le processeur (la file n'a rien reçu pour elle).
                unsafe {
                    let _ = self.copied.Signal(job.copy_value);
                }
            }
        }
        wait_for(&self.copied, self.last);
        // SAFETY : le tampon a été ouvert par `Map` (sous-ressource 0) ; plus aucune copie ne le lit.
        unsafe {
            self.upload.Unmap(0, None);
        }
    }

    /// Recopie l'image dans le tampon d'envoi et envoie sa copie vers la texture cachée ; faux si
    /// la file n'a pas pu la recevoir.
    unsafe fn copy(&mut self, job: &Job) -> bool {
        let row = (self.width * 4) as usize;
        let pitch = self.footprint.Footprint.RowPitch as usize;
        let pixels = &job.pixels[..row * self.height as usize];
        // SAFETY (de l'appelant) : le tampon d'envoi est ouvert et assez grand
        // (`GetCopyableFootprints`), et aucune copie ne le lit.
        unsafe {
            let base = self.mapped.add(self.footprint.Offset as usize);
            if pitch == row {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), base, row * self.height as usize);
            } else {
                for y in 0..self.height as usize {
                    std::ptr::copy_nonoverlapping(pixels.as_ptr().add(y * row), base.add(y * pitch), row);
                }
            }
            if self.alloc.Reset().is_err() || self.list.Reset(&self.alloc, None::<&ID3D12PipelineState>).is_err() {
                return false;
            }
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&self.raw[job.back]),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&self.upload),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: self.footprint,
                },
            };
            self.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            if self.list.Close().is_err() {
                return false;
            }
            // La texture cachée était montrée avant le dernier échange : la copie attend que la
            // file qui dessine ait fini ces images-là.
            if self.queue.Wait(&self.shown_done, job.shown_value).is_err() {
                return false;
            }
            let Ok(list) = self.list.cast::<ID3D12CommandList>() else {
                return false;
            };
            self.queue.ExecuteCommandLists(&[Some(list)]);
            self.queue.Signal(&self.copied, job.copy_value).is_ok()
        }
    }
}

/// Attend que la barrière `fence` atteigne `value` (sans événement : l'appel revient quand elle
/// est atteinte).
fn wait_for(fence: &ID3D12Fence, value: u64) {
    // SAFETY : attente documentée de DirectX 12.
    unsafe {
        if fence.GetCompletedValue() < value {
            let _ = fence.SetEventOnCompletion(value, windows::Win32::Foundation::HANDLE::default());
        }
    }
}

/// L'envoi d'un écran par la file de copie (une texture montrée, une cachée). (v439) La recopie
/// et l'envoi des commandes sur un fil à part (`Copier`) ; ici, sur le fil des images, l'échange
/// des textures quand la copie est finie.
pub(crate) struct AsyncUpload {
    /// La file qui dessine (celle de wgpu).
    direct: ID3D12CommandQueue,
    /// Fin des copies (valeur `copy_value`).
    copied: ID3D12Fence,
    copy_value: u64,
    /// La file qui dessine a fini les images d'avant le dernier échange (valeur `shown_value`).
    shown_done: ID3D12Fence,
    shown_value: u64,
    groups: [wgpu::BindGroup; 2],
    /// Les textures wgpu (gardées tant que leurs groupes servent).
    _textures: [wgpu::Texture; 2],
    /// Celle qui est montrée (0 ou 1) ; l'autre reçoit les copies.
    front: usize,
    /// Copie en cours vers la texture cachée (valeur de `copied` à attendre) et sa version.
    pending: Option<(u64, u64)>,
    /// Version de l'image montrée (aucune : rien encore).
    pub shown: Option<u64>,
    /// Dernière version envoyée (en cours ou montrée).
    pub sent: Option<u64>,
    pub width: u32,
    pub height: u32,
    /// (v439) Le fil d'envoi : ses images à copier, et lui.
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    worker: Option<std::thread::JoinHandle<()>>,
    /// (v439) Une copie a raté (carte perdue) : l'écran repasse par `write_texture`.
    failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl AsyncUpload {
    /// Rien si un des objets ne se crée pas (on garde alors `write_texture`).
    pub(crate) fn new(
        cq: &CopyQueue,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
    ) -> Option<Self> {
        match Self::create(cq, device, width, height, bgl, sampler) {
            Ok(u) => Some(u),
            Err(e) => {
                log::warn!("écrans : envoi par la file de copie impossible ({e}), envoi comme avant");
                None
            }
        }
    }

    fn create(
        cq: &CopyQueue,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
    ) -> windows::core::Result<Self> {
        let dev = &cq.dev;
        // SAFETY : créations documentées de DirectX 12, structures à leur taille.
        unsafe {
            let alloc: ID3D12CommandAllocator = dev.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)?;
            let list: ID3D12GraphicsCommandList =
                dev.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &alloc, None::<&ID3D12PipelineState>)?;
            list.Close()?;
            let copied: ID3D12Fence = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let shown_done: ID3D12Fence = dev.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let tex_desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Alignment: 0,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            };
            let default_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            };
            let make_tex = || -> windows::core::Result<ID3D12Resource> {
                let mut r: Option<ID3D12Resource> = None;
                dev.CreateCommittedResource(
                    &default_heap,
                    D3D12_HEAP_FLAG_NONE,
                    &tex_desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut r,
                )?;
                r.ok_or_else(windows::core::Error::empty)
            };
            let raw = [make_tex()?, make_tex()?];
            let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let mut total = 0u64;
            dev.GetCopyableFootprints(
                &tex_desc,
                0,
                1,
                0,
                Some(&mut footprint as *mut _),
                None,
                None,
                Some(&mut total as *mut _),
            );
            let buf_desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Alignment: 0,
                Width: total,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_UNKNOWN,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_NONE,
            };
            let upload_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_UPLOAD,
                ..Default::default()
            };
            let mut upload: Option<ID3D12Resource> = None;
            dev.CreateCommittedResource(
                &upload_heap,
                D3D12_HEAP_FLAG_NONE,
                &buf_desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut upload,
            )?;
            let upload = upload.ok_or_else(windows::core::Error::empty)?;
            let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
            // Rien n'est relu par le processeur (plage de lecture vide) ; gardé ouvert.
            upload.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 } as *const _), Some(&mut mapped as *mut _))?;
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let wrap = |r: &ID3D12Resource| {
                let hal = wgpu::hal::dx12::Device::texture_from_raw(
                    r.clone(),
                    wgpu::TextureFormat::Bgra8UnormSrgb,
                    wgpu::TextureDimension::D2,
                    size,
                    1,
                    1,
                );
                device.create_texture_from_hal::<wgpu::hal::api::Dx12>(
                    hal,
                    &wgpu::TextureDescriptor {
                        label: Some("écran (vidéo, file de copie)"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Bgra8UnormSrgb,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                )
            };
            let textures = [wrap(&raw[0]), wrap(&raw[1])];
            let group = |t: &wgpu::Texture| {
                let view = t.create_view(&Default::default());
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("écran (vidéo, file de copie)"),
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
            };
            let groups = [group(&textures[0]), group(&textures[1])];
            let copier = Copier {
                queue: cq.queue.clone(),
                alloc,
                list,
                copied: copied.clone(),
                shown_done: shown_done.clone(),
                upload,
                mapped: mapped.cast(),
                footprint,
                raw,
                width,
                height,
                last: 0,
            };
            let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = failed.clone();
            let (jobs, rx) = std::sync::mpsc::channel::<Job>();
            // (Sans fil, `copier` est lâché ici même avec son tampon : rien n'a été copié.)
            let worker = std::thread::Builder::new()
                .name("écrans : envoi à la carte".into())
                .spawn(move || copier.run(rx, &flag))
                .map_err(|e| {
                    log::warn!("écrans : fil d'envoi impossible ({e})");
                    windows::core::Error::empty()
                })?;
            Ok(Self {
                direct: cq.direct.clone(),
                copied,
                copy_value: 0,
                shown_done,
                shown_value: 0,
                groups,
                _textures: textures,
                front: 0,
                pending: None,
                shown: None,
                sent: None,
                width,
                height,
                jobs: Some(jobs),
                worker: Some(worker),
                failed,
            })
        }
    }

    /// Envoie l'image `version` (BGRA, `width * height * 4` octets au moins) vers la texture
    /// cachée ; faux si une copie est encore en cours (à reprendre à l'image suivante du jeu).
    /// (v439) L'image est passée au fil d'envoi, sans copie : il la recopie dans le tampon
    /// d'envoi et demande la copie.
    pub(crate) fn send(&mut self, version: u64, pixels: &std::sync::Arc<Vec<u8>>) -> bool {
        if self.pending.is_some() || pixels.len() < (self.width * self.height * 4) as usize {
            return false;
        }
        let Some(jobs) = self.jobs.as_ref() else {
            return false;
        };
        let job = Job {
            pixels: pixels.clone(),
            back: 1 - self.front,
            shown_value: self.shown_value,
            copy_value: self.copy_value + 1,
        };
        if jobs.send(job).is_err() {
            // Le fil n'est plus là : l'écran repasse par `write_texture` (`broken`).
            self.jobs = None;
            return false;
        }
        self.copy_value += 1;
        self.pending = Some((self.copy_value, version));
        self.sent = Some(version);
        true
    }

    /// (v439) L'envoi ne marche plus (copie ratée, fil d'envoi parti) : l'écran doit repasser
    /// par `write_texture`.
    pub(crate) fn broken(&self) -> bool {
        self.jobs.is_none() || self.failed.load(std::sync::atomic::Ordering::Acquire)
    }

    /// À chaque image du jeu, avant ses commandes : la copie finie, la texture cachée devient
    /// celle qui est montrée. Vrai si l'écran montre une nouvelle image.
    pub(crate) fn poll(&mut self) -> bool {
        let Some((value, version)) = self.pending else {
            return false;
        };
        // SAFETY : lecture d'une barrière de DirectX 12.
        if unsafe { self.copied.GetCompletedValue() } < value {
            return false;
        }
        // (v439) Une copie ratée (sa valeur posée par le processeur) : la texture cachée n'est
        // pas montrée (`broken`).
        if self.failed.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        self.pending = None;
        self.front = 1 - self.front;
        self.shown = Some(version);
        self.shown_value += 1;
        // SAFETY : appels documentés sur la file de wgpu, sur le fil qui lui envoie ses images :
        // les images suivantes attendent la copie (déjà finie : rien à attendre en pratique),
        // et le signal dit quand les images envoyées jusqu'ici (qui montraient l'autre
        // texture) seront finies.
        unsafe {
            let _ = self.direct.Wait(&self.copied, value);
            let _ = self.direct.Signal(&self.shown_done, self.shown_value);
        }
        true
    }

    /// Le groupe de liaison de la texture montrée (aucun tant qu'aucune image n'est arrivée).
    pub(crate) fn group(&self) -> Option<&wgpu::BindGroup> {
        self.shown.map(|_| &self.groups[self.front])
    }
}

// SAFETY : les objets de DirectX 12 sont utilisables depuis n'importe quel fil.
unsafe impl Send for AsyncUpload {}

impl Drop for AsyncUpload {
    /// (v439) Le fil d'envoi finit les copies qu'il a reçues, attend la dernière et rend le
    /// tampon d'envoi (`Copier::run`) : la file de copie ne touche alors plus aux textures.
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
