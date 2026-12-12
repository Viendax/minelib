//! Mesure des performances, image par image (thread principal) : temps de chaque phase,
//! événements (chunks reçus, grille du raytracing refaite, sauvegarde…), temps GPU.
//!
//! - **image lente** : une image bien plus longue que les précédentes est écrite dans le
//!   journal avec le détail de ses phases et de ce qui s'est passé pendant celle-ci ;
//! - **bilan** toutes les 10 s : FPS moyen, 1 % le plus lent, pire image, phases et GPU.

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Temps GPU d'une image (ms) : scène (opaques), anticrénelage, affichage + interface ; et
/// avec les lumières dynamiques : éclairage différé, translucides (passe à part), rayons
/// volumétriques, cartes d'ombre.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuTimes {
    pub scene: f32,
    pub taa: f32,
    pub present: f32,
    pub lights: f32,
    pub after: f32,
    pub volumetric: f32,
    /// Recomposition des rayons (pleine résolution), à part de leur marche (`volumetric`).
    pub vl_composite: f32,
    /// Éclairage différé d'un pixel sur quatre, à part du reste (`lights`).
    pub lights_half: f32,
    /// (v199) Lumières sur l'eau, le verre et la glace.
    pub water: f32,
    /// (v200) Image des joueurs et des objets reflétés dans l'eau.
    pub water_mirror: f32,
    pub bake: f32,
    /// (v399) Reflets (raytracing), carte d'ombre du soleil, boules de lumière.
    pub reflect: f32,
    pub sun: f32,
    pub balls: f32,
    /// (v426) Ombres des joueurs aux lumières, teinte des lumières par le verre, mouvement des
    /// ombres des joueurs, reprise des rayons, nuages, miroirs : sans mesure jusqu'ici.
    pub ent_shadows: f32,
    pub tint: f32,
    pub shadow_motion: f32,
    pub vl_resume: f32,
    pub clouds: f32,
    pub mirror: f32,
    /// (v512) Les reflets de reflets (`gpu_timer::MIRROR_DEEP`) ; `mirror` : les reflets directs.
    pub mirror_deep: f32,
    /// Du début de la scène à la fin de l'affichage, temps morts entre passes compris.
    pub span: f32,
    /// Entre la fin de l'image précédente et le début de celle-ci, pour la carte graphique
    /// (attente, ou travail d'un autre : bureau de Windows, navigateur des écrans) ; compté
    /// seulement quand les deux images ont été mesurées (`gap_n`).
    pub gap: f32,
    pub gap_n: u32,
    /// (v316) Toutes les commandes de l'image sur la carte, de la première à la dernière,
    /// passes sans mesure comprises (nuages, carte du soleil, miroirs, boules de lumière…) ;
    /// compté seulement quand la carte sait horodater hors d'une passe (`whole_n`).
    pub whole: f32,
    pub whole_n: u32,
    /// (v321) Entre deux images, sur la carte : de l'horodatage écrit après la présentation
    /// au début des commandes de l'image (les données envoyées pour elle, copiées avant).
    pub upload: f32,
    pub upload_n: u32,
    /// (v321) Entre deux images, sur la carte : de la fin de l'image d'avant à l'horodatage
    /// écrit après sa présentation (la présentation, et ce que Windows ou d'autres
    /// programmes font tourner sur la carte pendant ce temps).
    pub presenting: f32,
    pub presenting_n: u32,
    /// (v439) Dans la trace seulement (`Trace`), l'horloge de la carte ramenée à celle du
    /// processeur (ms ; NaN : pas su) : le processeur a envoyé l'image tant après la fin de
    /// l'image d'avant sur la carte (`late`, négatif : avant) ; la carte l'a commencée tant
    /// après (`start`) ; du réveil du processeur (fin de son attente de la carte) à l'envoi
    /// (`path`) ; et ce réveil tant après la fin de l'image qu'il attendait (`wake`).
    pub sync: Option<[f32; 4]>,
}

impl GpuTimes {
    pub fn total(&self) -> f32 {
        self.scene
            + self.taa
            + self.present
            + self.lights
            + self.after
            + self.volumetric
            + self.vl_composite
            + self.lights_half
            + self.water
            + self.water_mirror
            + self.bake
            + self.reflect
            + self.sun
            + self.balls
            + self.ent_shadows
            + self.tint
            + self.shadow_motion
            + self.vl_resume
            + self.clouds
            + self.mirror
            + self.mirror_deep
    }

    /// Passes des lumières dynamiques et translucides, pour le journal (vide sans elles).
    fn extra(&self, k: f32) -> String {
        let parts: Vec<String> = [
            ("translucides", self.after),
            ("lumières : un pixel sur quatre", self.lights_half),
            ("lumières", self.lights),
            ("lumières sur l'eau", self.water),
            ("reflets dans l'eau", self.water_mirror),
            ("rayons", self.volumetric),
            ("recomposition des rayons", self.vl_composite),
            ("cartes d'ombre", self.bake),
            ("reflets", self.reflect),
            ("ombres au soleil", self.sun),
            ("boules de lumière", self.balls),
            ("ombres des joueurs aux lumières", self.ent_shadows),
            ("teinte du verre", self.tint),
            ("mouvement des ombres des joueurs", self.shadow_motion),
            ("reprise des rayons", self.vl_resume),
            ("nuages", self.clouds),
            ("miroirs (reflets directs)", self.mirror),
            ("miroirs (reflets de reflets)", self.mirror_deep),
        ]
        .iter()
        .filter(|(_, v)| *v > 0.0)
        .map(|(n, v)| format!("{n} {:.2}", v / k))
        .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!(", {}", parts.join(", "))
        }
    }
}

#[derive(Default)]
struct Frame {
    phases: Vec<(&'static str, Duration)>,
    /// (v408) Parties de phases déjà mesurées (`detail`) : au journal, pas dans le total.
    details: Vec<(&'static str, Duration)>,
    events: Vec<String>,
}

struct Perf {
    frame: Frame,
    /// Durées des images des ~2 dernières secondes, et leur somme (FPS moyen glissant).
    recent: std::collections::VecDeque<f32>,
    recent_sum: f32,
    // Bilan périodique.
    window_start: Instant,
    window_times: Vec<f32>,
    window_phases: Vec<(&'static str, Duration)>,
    window_gpu: (GpuTimes, u32),
    window_slow: u32,
    /// Journal des images lentes limité (pas plus de 5 par seconde).
    slow_logged: (Instant, u32),
    gpu_last: Option<GpuTimes>,
    /// Temps GPU de la scène lissé (ms), pour les réglages automatiques.
    gpu_smooth: Option<f32>,
    /// Temps « hors mesure » de la dernière image (ms).
    last_other_ms: f32,
    last_end: Instant,
    /// Compteurs du bilan (chunks maillés…), remis à zéro toutes les 10 s.
    window_counts: Vec<(&'static str, u64)>,
    /// Moyennes du bilan (somme, nombre).
    window_gauges: Vec<(&'static str, f64, u32)>,
    /// (v191) Images depuis le lancement, et le blocage précédent (voir `stall`).
    frames: u64,
    last_stall: Option<(Instant, u64)>,
    stalls: u32,
    /// (v437) La trace image par image (`Trace`), ouverte à la première image si on la demande.
    trace: TraceState,
}

/// (v437) « Vise 175 FPS au plus bas » : le bilan de 10 s dit la moyenne du 1 % des images les
/// plus lentes, pas ce qu'elles ont de différent des autres. Si le fichier `trace_images` existe
/// dans le dossier du jeu au lancement, chaque image et chaque mesure de la carte sont écrites
/// dans `logs/images_<secondes Unix>.csv`, 10 minutes au plus (une dizaine de Mo à 200 images
/// par seconde) :
/// - `F` : temps depuis le début de la trace (ms), durée de l'image (ms), ses phases d'au moins
///   0,3 ms (`nom=ms` séparés par `;`), ses compteurs (`nom=n`), ses événements ;
/// - `G` : arrivée de la mesure (ms), puis pour l'image mesurée par la carte (quelques images
///   plus tôt) : toutes les commandes, entre deux images, dont les données envoyées, dont la
///   présentation (vides si non mesurés), puis les passes (ms) dans l'ordre de l'en-tête ;
///   (v439) puis, l'horloge de la carte ramenée à celle du processeur (voir `GpuTimes::sync`) :
///   l'envoi après la fin de l'image d'avant, le début après l'envoi, du réveil à l'envoi, et
///   le réveil après la fin de l'image attendue.
///
/// Rien d'autre ne change : sans le fichier, rien n'est écrit ni compté en plus.
struct Trace {
    out: std::io::BufWriter<std::fs::File>,
    start: Instant,
    flushed: Instant,
    /// Compteurs (`count`) de l'image en cours.
    counts: Vec<(&'static str, u64)>,
}

enum TraceState {
    Unchecked,
    Off,
    On(Box<Trace>),
}

/// (v437) Durée la plus longue d'une trace (`Trace`).
const TRACE_MAX: Duration = Duration::from_secs(600);

impl Trace {
    fn open() -> Option<Self> {
        let dir = minelib_assets::data_dir();
        if !dir.join("trace_images").exists() {
            return None;
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = dir.join("logs").join(format!("images_{secs}.csv"));
        let file = match std::fs::File::create(&path) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("trace image par image : {} impossible ({e})", path.display());
                return None;
            }
        };
        let mut out = std::io::BufWriter::with_capacity(1 << 20, file);
        use std::io::Write;
        let _ = writeln!(
            out,
            "# F,t ms,image ms,phases,compteurs,événements\n# G,t ms,toutes les commandes,entre deux images,données envoyées,présentation,scène,translucides,lumières,lumières sur l'eau,rayons,recomposition des rayons,reprise des rayons,cartes d'ombre,teinte du verre,nuages,TAA,affichage,somme des passes,envoi après la fin de l'image d'avant,début après l'envoi,du réveil à l'envoi,réveil après la fin attendue"
        );
        log::info!("trace image par image : {} (10 min au plus)", path.display());
        Some(Self {
            out,
            start: Instant::now(),
            flushed: Instant::now(),
            counts: Vec::new(),
        })
    }

    /// Une ligne ; le fichier est vidé sur le disque chaque seconde.
    fn line(&mut self, text: std::fmt::Arguments) {
        use std::io::Write;
        let _ = self.out.write_fmt(text);
        let _ = self.out.write_all(b"\n");
        if self.flushed.elapsed() >= Duration::from_secs(1) {
            let _ = self.out.flush();
            self.flushed = Instant::now();
        }
    }

    fn ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }
}

/// (v437) Un nom de phase ou de compteur dans un champ de la trace (sans `,` ni `;`).
fn trace_name(name: &str) -> String {
    name.replace([',', ';'], " ")
}

impl Default for Perf {
    fn default() -> Self {
        Self {
            frame: Frame::default(),
            recent: std::collections::VecDeque::with_capacity(4096),
            recent_sum: 0.0,
            window_start: Instant::now(),
            window_times: Vec::with_capacity(4096),
            window_phases: Vec::new(),
            window_gpu: (GpuTimes::default(), 0),
            window_slow: 0,
            slow_logged: (Instant::now(), 0),
            gpu_last: None,
            gpu_smooth: None,
            last_other_ms: 0.0,
            last_end: Instant::now(),
            window_counts: Vec::new(),
            window_gauges: Vec::new(),
            frames: 0,
            last_stall: None,
            stalls: 0,
            trace: TraceState::Unchecked,
        }
    }
}

thread_local! {
    static PERF: RefCell<Perf> = RefCell::new(Perf::default());
}

/// Mesure une phase jusqu'à la fin de la portée (`let _p = perf::scope("…");`).
pub struct Scope {
    name: &'static str,
    start: Instant,
    detail: bool,
}

impl Drop for Scope {
    fn drop(&mut self) {
        let d = self.start.elapsed();
        if self.detail {
            add_detail(self.name, d);
        } else {
            add_phase(self.name, d);
        }
    }
}

pub fn scope(name: &'static str) -> Scope {
    Scope {
        name,
        start: Instant::now(),
        detail: false,
    }
}

/// (v408) Mesure une partie d'une phase déjà mesurée (dans la portée d'un `scope`) : écrite
/// au journal avec les phases, mais pas comptée deux fois dans le temps de l'image (sinon le
/// temps « hors mesure », ce qui reste, serait trop petit d'autant). Son nom dit de quelle
/// phase elle fait partie (« jeu : dont … »).
pub fn detail(name: &'static str) -> Scope {
    Scope {
        name,
        start: Instant::now(),
        detail: true,
    }
}

fn add_detail(name: &'static str, d: Duration) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        match p.frame.details.iter_mut().find(|(n, _)| *n == name) {
            Some((_, t)) => *t += d,
            None => p.frame.details.push((name, d)),
        }
    });
}

pub fn add_phase(name: &'static str, d: Duration) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        match p.frame.phases.iter_mut().find(|(n, _)| *n == name) {
            Some((_, t)) => *t += d,
            None => p.frame.phases.push((name, d)),
        }
    });
}

/// Ce qui s'est passé pendant l'image (affiché si elle est lente).
pub fn event(text: impl FnOnce() -> String) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        if p.frame.events.len() < 16 {
            let t = text();
            p.frame.events.push(t);
        }
    });
}

/// Compte un événement pour le bilan (affiché par seconde).
pub fn count(name: &'static str, n: u64) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        if let TraceState::On(t) = &mut p.trace {
            match t.counts.iter_mut().find(|(k, _)| *k == name) {
                Some((_, v)) => *v += n,
                None => t.counts.push((name, n)),
            }
        }
        match p.window_counts.iter_mut().find(|(k, _)| *k == name) {
            Some((_, v)) => *v += n,
            None => p.window_counts.push((name, n)),
        }
    });
}

/// Valeur dont le bilan donne la moyenne (triangles par image…).
pub fn gauge(name: &'static str, v: f32) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        match p.window_gauges.iter_mut().find(|(k, _, _)| *k == name) {
            Some((_, s, n)) => {
                *s += v as f64;
                *n += 1;
            }
            None => p.window_gauges.push((name, v as f64, 1)),
        }
    });
}

/// Temps « hors mesure » de la dernière image (ms) : temps perdu par le thread du jeu en
/// dehors de son travail (système, fenêtre, autres threads).
pub fn last_unmeasured_ms() -> f32 {
    PERF.with(|p| p.borrow().last_other_ms)
}

/// Temps GPU de la scène par image (ms), lissé sur quelques centaines d'images. Sans
/// l'anticrénelage ni l'affichage, dont le coût ne dépend pas de ce qui est dessiné.
pub fn gpu_scene_recent() -> Option<f32> {
    PERF.with(|p| p.borrow().gpu_smooth)
}

/// Temps GPU mesurés (avec quelques images de retard).
pub fn gpu(t: GpuTimes) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        if let TraceState::On(tr) = &mut p.trace {
            let opt = |v: f32, n: u32| if n > 0 { format!("{:.3}", v / n as f32) } else { String::new() };
            let ms = tr.ms();
            tr.line(format_args!(
                "G,{ms:.3},{},{},{},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{}",
                opt(t.whole, t.whole_n),
                opt(t.gap, t.gap_n),
                opt(t.upload, t.upload_n),
                opt(t.presenting, t.presenting_n),
                t.scene,
                t.after,
                t.lights + t.lights_half,
                t.water,
                t.volumetric,
                t.vl_composite,
                t.vl_resume,
                t.bake,
                t.tint,
                t.clouds,
                t.taa,
                t.present,
                t.total(),
                // (v439) Après les passes : l'horloge de la carte ramenée à celle du processeur.
                t.sync.map_or_else(
                    || ",,,".to_string(),
                    |v| v
                        .map(|x| if x.is_finite() { format!("{x:.3}") } else { String::new() })
                        .join(",")
                ),
            ));
        }
        p.gpu_last = Some(t);
        // La scène entière : opaques, translucides (passe à part) et lumières.
        let scene = t.scene
            + t.after
            + t.lights
            + t.lights_half
            + t.water
            + t.water_mirror
            + t.volumetric
            + t.vl_composite
            + t.bake;
        p.gpu_smooth = Some(match p.gpu_smooth {
            Some(v) => v + (scene - v) * 0.02,
            None => scene,
        });
        p.window_gpu.0.scene += t.scene;
        p.window_gpu.0.taa += t.taa;
        p.window_gpu.0.present += t.present;
        p.window_gpu.0.lights += t.lights;
        p.window_gpu.0.after += t.after;
        p.window_gpu.0.volumetric += t.volumetric;
        p.window_gpu.0.vl_composite += t.vl_composite;
        p.window_gpu.0.lights_half += t.lights_half;
        p.window_gpu.0.water += t.water;
        p.window_gpu.0.water_mirror += t.water_mirror;
        p.window_gpu.0.bake += t.bake;
        p.window_gpu.0.reflect += t.reflect;
        p.window_gpu.0.sun += t.sun;
        p.window_gpu.0.balls += t.balls;
        p.window_gpu.0.ent_shadows += t.ent_shadows;
        p.window_gpu.0.tint += t.tint;
        p.window_gpu.0.shadow_motion += t.shadow_motion;
        p.window_gpu.0.vl_resume += t.vl_resume;
        p.window_gpu.0.clouds += t.clouds;
        p.window_gpu.0.mirror += t.mirror;
        p.window_gpu.0.mirror_deep += t.mirror_deep;
        p.window_gpu.0.span += t.span;
        p.window_gpu.0.gap += t.gap;
        p.window_gpu.0.gap_n += t.gap_n;
        p.window_gpu.0.whole += t.whole;
        p.window_gpu.0.whole_n += t.whole_n;
        p.window_gpu.0.upload += t.upload;
        p.window_gpu.0.upload_n += t.upload_n;
        p.window_gpu.0.presenting += t.presenting;
        p.window_gpu.0.presenting_n += t.presenting_n;
        p.window_gpu.1 += 1;
    });
}

fn fmt_phases(phases: &[(&'static str, Duration)], div: f32) -> String {
    let mut v: Vec<_> = phases
        .iter()
        .map(|(n, d)| (*n, d.as_secs_f32() * 1000.0 / div))
        .collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.iter()
        .filter(|(_, ms)| *ms >= 0.01)
        .map(|(n, ms)| format!("{n} {ms:.2}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Fin d'image : mesure le temps réel depuis la fin de la précédente, journalise les
/// chutes et le bilan.
/// (v191) Une image bloquée longtemps dans un appel au système (demande de l'image de la
/// fenêtre, présentation) : ce n'est pas du travail du jeu, c'est Windows ou le pilote qui
/// n'a pas rendu la main. Le journal garde de quoi reconnaître le coupable d'une session à
/// l'autre : depuis quand, combien d'images, et l'état de la carte.
/// Rend (numéro du blocage, secondes depuis le précédent, images depuis le précédent).
pub fn stall(ms: f32) -> (u32, f32, u64) {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        p.stalls += 1;
        let (since, frames) = match p.last_stall {
            Some((t, f)) => (t.elapsed().as_secs_f32(), p.frames - f),
            None => (f32::NAN, p.frames),
        };
        p.last_stall = Some((Instant::now() - Duration::from_secs_f32(ms / 1000.0), p.frames));
        (p.stalls, since, frames)
    })
}

/// Moyenne d'une mesure du bilan en cours (température, mémoire vidéo…).
pub fn gauge_now(name: &str) -> Option<f32> {
    PERF.with(|p| {
        p.borrow()
            .window_gauges
            .iter()
            .find(|(k, _, _)| *k == name)
            .map(|(_, s, n)| (s / (*n).max(1) as f64) as f32)
    })
}

/// (v439) La trace image par image est-elle en cours (`Trace`) ? (Les mesures qui ne servent
/// qu'à elle ne coûtent rien sans elle.)
pub fn tracing() -> bool {
    PERF.with(|p| matches!(p.borrow().trace, TraceState::On(_)))
}

/// (v437) L'image qui se termine, dans la trace (`Trace`) si elle est demandée.
fn trace_frame(p: &mut Perf, frame: &Frame, dt: f32) {
    if matches!(p.trace, TraceState::Unchecked) {
        p.trace = Trace::open().map_or(TraceState::Off, |t| TraceState::On(Box::new(t)));
    }
    let TraceState::On(t) = &mut p.trace else {
        return;
    };
    let phases: Vec<String> = frame
        .phases
        .iter()
        .filter(|(_, d)| *d >= Duration::from_micros(300))
        .map(|(n, d)| format!("{}={:.2}", trace_name(n), d.as_secs_f32() * 1000.0))
        .collect();
    let counts: Vec<String> = t.counts.drain(..).map(|(n, v)| format!("{}={v}", trace_name(n))).collect();
    let events = trace_name(&frame.events.join(" / "));
    let ms = t.ms();
    t.line(format_args!("F,{ms:.3},{:.3},{},{},{events}", dt * 1000.0, phases.join(";"), counts.join(";")));
    let done = t.start.elapsed() >= TRACE_MAX;
    if done {
        t.line(format_args!("# fin : 10 minutes"));
        use std::io::Write;
        let _ = t.out.flush();
        log::info!("trace image par image : finie (10 min)");
    }
    if done {
        p.trace = TraceState::Off;
    }
}

pub fn frame_end() {
    PERF.with(|p| {
        let mut p = p.borrow_mut();
        let p = &mut *p;
        p.frames += 1;
        let now = Instant::now();
        let dt = now.duration_since(p.last_end).as_secs_f32();
        p.last_end = now;
        let mut frame = std::mem::take(&mut p.frame);
        // Temps hors des phases mesurées (fenêtre, événements, système).
        let measured: Duration = frame.phases.iter().map(|(_, d)| *d).sum();
        let other = Duration::from_secs_f32(dt).saturating_sub(measured);
        p.last_other_ms = other.as_secs_f32() * 1000.0;
        frame.phases.push(("hors mesure (fenêtre, système)", other));
        // (v408) Les parties de phases (`detail`) : écrites avec elles, hors du total.
        frame.phases.append(&mut frame.details);
        trace_frame(p, &frame, dt);

        // Durée moyenne d'une image sur les ~2 dernières secondes (avant celle-ci).
        let avg = if p.recent.is_empty() { dt } else { p.recent_sum / p.recent.len() as f32 };
        let warm = p.recent_sum > 1.0;
        p.recent.push_back(dt);
        p.recent_sum += dt;
        while p.recent_sum > 2.0 && p.recent.len() > 1 {
            p.recent_sum -= p.recent.pop_front().unwrap_or(0.0);
        }

        // Chute : image au moins 2 × plus longue que la moyenne et 2 ms de plus.
        let slow = warm && dt > (avg * 2.0).max(avg + 0.004);
        if slow {
            p.window_slow += 1;
            let now = Instant::now();
            // Au plus 2 lignes toutes les 5 s : le journal ne doit pas peser sur le jeu.
            if now.duration_since(p.slow_logged.0) > Duration::from_secs(5) {
                p.slow_logged = (now, 0);
            }
            if p.slow_logged.1 < 2 {
                p.slow_logged.1 += 1;
                let gpu = p.gpu_last.map_or(String::new(), |g| {
                    format!(" | GPU (dernière mesure) : scène {:.2}{}, TAA {:.2}, affichage {:.2} ms", g.scene, g.extra(1.0), g.taa, g.present)
                });
                let ev = if frame.events.is_empty() { "aucun".to_string() } else { frame.events.join(" ; ") };
                log::warn!(
                    "chute : {:.1} ms soit {:.0} FPS (moyenne {:.0} FPS, {:.2} ms) | CPU : {}{gpu} | événements : {ev}",
                    dt * 1000.0,
                    1.0 / dt.max(1e-6),
                    1.0 / avg.max(1e-6),
                    avg * 1000.0,
                    fmt_phases(&frame.phases, 1.0),
                );
            }
        }

        // Bilan toutes les 10 s.
        p.window_times.push(dt);
        for (n, d) in &frame.phases {
            match p.window_phases.iter_mut().find(|(m, _)| m == n) {
                Some((_, t)) => *t += *d,
                None => p.window_phases.push((n, *d)),
            }
        }
        if p.window_start.elapsed() >= Duration::from_secs(10) && !p.window_times.is_empty() {
            let n = p.window_times.len() as f32;
            let total: f32 = p.window_times.iter().sum();
            let mut sorted = p.window_times.clone();
            sorted.sort_by(|a, b| b.total_cmp(a));
            let worst1 = &sorted[..(sorted.len() / 100).max(1)];
            let low1 = worst1.len() as f32 / worst1.iter().sum::<f32>().max(1e-6);
            let gpu = if p.window_gpu.1 > 0 {
                let k = p.window_gpu.1 as f32;
                let g = p.window_gpu.0;
                let gap = if g.gap_n > 0 {
                    format!(", entre deux images : {:.2}", g.gap / g.gap_n as f32)
                } else {
                    String::new()
                };
                let whole = if g.whole_n > 0 {
                    format!(", toutes les commandes : {:.2}", g.whole / g.whole_n as f32)
                } else {
                    String::new()
                };
                let split = if g.upload_n > 0 && g.presenting_n > 0 {
                    format!(
                        " [dont présentation et autres programmes {:.2}, données envoyées {:.2}]",
                        g.presenting / g.presenting_n as f32,
                        g.upload / g.upload_n as f32
                    )
                } else {
                    String::new()
                };
                format!(" | GPU moyen : scène {:.2}{}, TAA {:.2}, affichage {:.2} ms (du début à la fin : {:.2}{whole}{gap}{split})", g.scene / k, g.extra(k), g.taa / k, g.present / k, g.span / k)
            } else {
                " | GPU : mesure indisponible".to_string()
            };
            let secs = p.window_start.elapsed().as_secs_f32().max(1e-3);
            let counts = if p.window_counts.is_empty() {
                String::new()
            } else {
                let c: Vec<String> = p.window_counts.iter().map(|(k, v)| format!("{k} {:.1}/s", *v as f32 / secs)).collect();
                format!(" | {}", c.join(", "))
            };
            p.window_counts.clear();
            let gauges: String = p
                .window_gauges
                .iter()
                .map(|(k, s, n)| format!(" | {k} : {:.0}", s / (*n).max(1) as f64))
                .collect();
            let counts = counts + &gauges;
            p.window_gauges.clear();
            log::info!(
                "bilan 10 s : {:.0} FPS moyen, 1 % bas {:.0} FPS, pire image {:.1} ms, {} chutes | CPU moyen (ms) : {}{gpu}{counts}",
                n / total.max(1e-6),
                low1,
                sorted[0] * 1000.0,
                p.window_slow,
                fmt_phases(&p.window_phases, n),
            );
            p.window_start = Instant::now();
            p.window_times.clear();
            p.window_phases.clear();
            p.window_gpu = (GpuTimes::default(), 0);
            p.window_slow = 0;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v408) Une partie de phase (`detail`) est écrite au journal avec les phases, mais pas
    /// comptée une seconde fois dans le temps de l'image : le temps « hors mesure » reste celui
    /// passé hors des phases (une phase, elle, le réduit d'autant).
    #[test]
    fn a_detail_is_not_counted_twice() {
        frame_end();
        {
            let _d = detail("essai : dont attente");
            std::thread::sleep(Duration::from_millis(6));
        }
        frame_end();
        assert!(last_unmeasured_ms() >= 5.0, "{} ms", last_unmeasured_ms());
        let t = Instant::now();
        {
            let _p = scope("essai : attente");
            std::thread::sleep(Duration::from_millis(6));
        }
        frame_end();
        let total = t.elapsed().as_secs_f32() * 1000.0;
        assert!(last_unmeasured_ms() < total - 5.0, "{} ms sur {total} ms", last_unmeasured_ms());
    }
}
