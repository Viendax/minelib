//! (v388) Sonorisation : la voix d'un joueur dont le micro est allumé, diffusée par les
//! haut-parleurs à portée de lui (v493 : la distance de `machines::HEAR` ; « tous jusqu'à 16 blocs de moi, calcule bien le son comme
//! dans la réalité », Viendax, 29 novembre), jusqu'à deux fois la portée de la voix (96 blocs),
//! avec « l'effet un peu réverbéré, exactement le même que quand on parle dans un micro sur
//! scène ; l'effet s'amplifie réalistement avec des mesures en fonction de la distance ».
//!
//! Chez celui qui écoute, chaque haut-parleur est une source à sa place :
//! - **son retard** : la distance à la vitesse du son (343 m/s, un bloc = un mètre) : à 34
//!   blocs, un dixième de seconde ; plusieurs haut-parleurs font l'écho d'une grande scène ;
//! - **sa direction** : à gauche ou à droite de celui qui écoute (panoramique à puissance
//!   constante) ;
//! - **sa force** : comme la voix (48 blocs), deux fois plus loin, au volume du micro (50 % :
//!   la voix de celui qui parle, au pied du haut-parleur) ;
//! - **l'air** : les aigus se perdent avec la distance (un passe-bas qui descend de 8 kHz) ;
//! - **la réverbération** : le son direct baisse avec la distance, le son réverbéré (la salle,
//!   la scène) beaucoup moins : à la distance critique (`CRITICAL`), autant de l'un que de
//!   l'autre ; plus loin, la réverbération l'emporte. L'énergie totale suit la force du
//!   haut-parleur (le son direct au carré plus le réverbéré au carré).
//!
//! Le calcul se fait sur le fil du son (`Source`, 16 kHz stéréo) à partir de ce que le jeu lui
//! dit à chaque image (`set` : les haut-parleurs vus de l'oreille) et des paquets de voix
//! reçus (`feed`). La voix directe (de la bouche de celui qui parle, à 48 blocs) ne change pas.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glam::Vec3;
use minelib_world::{registry, ChunkPos, World, CHUNK_SIZE};

/// Les haut-parleurs à tant de blocs d'un micro allumé le diffusent. (v493) La même distance
/// que celle où les machines de soirée se relient à la télé (`machines::HEAR`), et pas un
/// nombre à part (16 avant) : « les haut-parleurs à (le même nombre de blocs de distance que
/// les machines qui se connectent à la télé ; si je la change, cette distance change aussi)
/// blocs de toi » (Viendax, 12 décembre 2026). **Qui change cette distance change
/// `machines::HEAR`, et seulement elle.**
pub const SPEAKER_REACH: f32 = crate::machines::HEAR;
/// Portée d'un haut-parleur : deux fois celle de la voix (48 blocs).
pub const RANGE: f32 = 96.0;
/// Vitesse du son (blocs, c'est-à-dire mètres, par seconde).
pub const SOUND_SPEED: f32 = 343.0;
/// Distance critique (blocs) : là, autant de son réverbéré que de son direct.
pub const CRITICAL: f32 = 10.0;
/// Haut-parleurs au plus par voix (les plus forts chez celui qui écoute).
pub const MAX_TAPS: usize = 16;
/// Aigus gardés tout près (Hz), et distance (blocs) où ils sont deux fois moins hauts.
const AIR_TOP: f32 = 8000.0;
const AIR_HALF: f32 = 60.0;

/// Cadence du calcul : celle de la voix.
const RATE: u32 = minelib_net::voice::RATE;

/// Ce qui arrive d'un haut-parleur à l'oreille de celui qui écoute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tap {
    /// Retard (s).
    pub delay: f32,
    /// Son direct : gauche, droite (amplitude).
    pub gain: [f32; 2],
    /// Aigus gardés (Hz).
    pub cutoff: f32,
    /// Part envoyée à la réverbération (amplitude).
    pub send: f32,
}

/// Le haut-parleur en `speaker`, entendu par une oreille en `ear` dont la droite est `right`
/// (horizontal, longueur 1), pour un micro au volume `volume` (0 à 1). `None` : trop loin.
pub fn tap(ear: Vec3, right: Vec3, speaker: Vec3, volume: f32) -> Option<Tap> {
    let d = ear.distance(speaker);
    if d >= RANGE || volume <= 0.0 {
        return None;
    }
    // Sa force : la loi de la voix (droite jusqu'à 48 blocs), deux fois plus loin.
    let level = 2.0 * volume * (1.0 - d / RANGE);
    // Direct et réverbéré : leur rapport est celui de la distance critique (en énergie,
    // (CRITICAL / d)²) ; leur somme d'énergie, celle de la force.
    let r = d / CRITICAL;
    let norm = (1.0 + r * r).sqrt();
    let (dry, wet) = (level / norm, level * r / norm);
    // Direction : panoramique à puissance constante (−1 à gauche, +1 à droite).
    let to = speaker - ear;
    let x = if to.length_squared() > 1e-6 {
        to.normalize().dot(right).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let a = (x + 1.0) * std::f32::consts::FRAC_PI_4;
    Some(Tap {
        delay: d / SOUND_SPEED,
        gain: [dry * a.cos(), dry * a.sin()],
        cutoff: AIR_TOP / (1.0 + d / AIR_HALF),
        send: wet,
    })
}

/// Les haut-parleurs `speakers` qui diffusent un micro en `mic` (à `SPEAKER_REACH` de lui),
/// entendus de l'oreille en `ear` (droite `right`), au volume `volume` : les `MAX_TAPS` plus
/// forts.
pub fn taps(mic: Vec3, ear: Vec3, right: Vec3, speakers: &[Vec3], volume: f32) -> Vec<Tap> {
    let mut out: Vec<Tap> = speakers
        .iter()
        .filter(|s| s.distance(mic) <= SPEAKER_REACH)
        .filter_map(|s| tap(ear, right, *s, volume))
        .collect();
    let force = |t: &Tap| t.gain[0] * t.gain[0] + t.gain[1] * t.gain[1] + t.send * t.send;
    out.sort_by(|a, b| force(b).total_cmp(&force(a)));
    out.truncate(MAX_TAPS);
    out
}

/// (v388) Portée du son d'un écran : « 48 blocs, comme la voix ». Par un haut-parleur à
/// `TV_SPEAKER_REACH` blocs de lui, deux fois plus (`RANGE`, depuis le haut-parleur).
pub const TV_RANGE: f32 = 48.0;
/// (v394) « La télé dessert tous les blocs machine jusqu'à 32 blocs finalement, dont les
/// enceintes » (Viendax, 29 novembre, 15 h 43) : les haut-parleurs à 32 blocs d'un écran
/// diffusent son son (16 avant), comme les machines de soirée le suivent jusqu'à 32 blocs
/// (`machines::HEAR`). (v493) Ceux d'un micro aussi (`SPEAKER_REACH`) : une seule distance,
/// celle de `machines::HEAR`.
pub const TV_SPEAKER_REACH: f32 = crate::machines::HEAR;

/// (v388) Le son d'un écran en `tv`, entendu en `ear` (0 à 1) : le sien (droit jusqu'à 48
/// blocs, comme la voix), et celui des haut-parleurs à `TV_SPEAKER_REACH` blocs de lui (32
/// depuis la v394 ; droit jusqu'à 96 blocs de chacun). Comme dans la réalité, les énergies s'ajoutent (la racine de la somme des carrés),
/// jamais plus fort que l'écran tout près.
pub fn tv_gain(ear: Vec3, tv: Vec3, speakers: &[Vec3]) -> f32 {
    let direct = (1.0 - ear.distance(tv) / TV_RANGE).max(0.0);
    let energy = speakers
        .iter()
        .filter(|s| s.distance(tv) <= TV_SPEAKER_REACH)
        .map(|s| (1.0 - ear.distance(*s) / RANGE).max(0.0).powi(2))
        .sum::<f32>()
        + direct * direct;
    energy.sqrt().min(1.0)
}

/// (v388) Les haut-parleurs posés autour de la caméra (le milieu de leur bloc), relevés deux
/// fois par seconde dans les chunks chargés (chacun tient la liste de ses blocs à part :
/// `Chunk::emitters`), jusqu'à `RANGE` blocs : plus loin, on ne les entend pas.
#[derive(Default)]
pub struct Speakers {
    pub found: Vec<Vec3>,
    scan_in: f32,
}

impl Speakers {
    pub fn scan(&mut self, world: &World, cam: Vec3, dt: f32) {
        self.scan_in -= dt;
        if self.scan_in > 0.0 {
            return;
        }
        self.scan_in = 0.5;
        self.found.clear();
        let r = (RANGE as i32 + CHUNK_SIZE as i32) / CHUNK_SIZE as i32;
        let c0 = ChunkPos::containing(cam.x.floor() as i32, cam.z.floor() as i32);
        for cz in c0.z - r..=c0.z + r {
            for cx in c0.x - r..=c0.x + r {
                let Some(ch) = world.chunk(ChunkPos { x: cx, z: cz }) else {
                    continue;
                };
                let (ox, oz) = (cx * CHUNK_SIZE as i32, cz * CHUNK_SIZE as i32);
                for ([x, y, z], id) in ch.emitters() {
                    if !registry::is_speaker(id) {
                        continue;
                    }
                    let at = Vec3::new(
                        (ox + x as i32) as f32 + 0.5,
                        y as f32 + 0.5,
                        (oz + z as i32) as f32 + 0.5,
                    );
                    if at.distance(cam) <= RANGE + 1.0 {
                        self.found.push(at);
                    }
                }
            }
        }
    }

    /// Ceux qui diffusent ce qui se dit ou se joue en `at` (à `SPEAKER_REACH` au plus).
    pub fn near(&self, at: Vec3) -> Vec<Vec3> {
        self.found
            .iter()
            .copied()
            .filter(|s| s.distance(at) <= SPEAKER_REACH)
            .collect()
    }
}

/// Ce que le jeu et le fil du son partagent pour une voix.
pub struct Shared {
    /// Voix reçue, pas encore jouée (16 kHz, −1..1).
    input: VecDeque<f32>,
    taps: Vec<Tap>,
    /// Volume de celui qui écoute pour cette voix (son réglage, celui de la voix).
    master: f32,
    /// Plus de haut-parleur pour cette voix : la source finit (sa réverbération) et s'arrête.
    closed: bool,
    /// La source s'est arrêtée (une autre la remplacera au besoin).
    ended: bool,
    last_feed: Instant,
}

/// Au plus tant de voix en attente (s) : au-delà, le retard accumulé est jeté (comme la voix
/// directe).
const MAX_QUEUE: f32 = 0.25;
/// Sans voix depuis tant (s), une source s'arrête (et repart au paquet suivant).
const IDLE_STOP: f32 = 4.0;

fn table() -> &'static Mutex<HashMap<u64, Arc<Mutex<Shared>>>> {
    static T: std::sync::OnceLock<Mutex<HashMap<u64, Arc<Mutex<Shared>>>>> =
        std::sync::OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

/// La voix de `who` passe par ces haut-parleurs (`taps`), à ce volume (`master`) : à chaque
/// image, pour chaque voix diffusée. Une source est lancée au besoin (`start` : sur le fil du
/// son).
pub fn set(who: u64, taps: Vec<Tap>, master: f32, start: impl FnOnce(Arc<Mutex<Shared>>)) {
    let Ok(mut t) = table().lock() else { return };
    let alive = t
        .get(&who)
        .is_some_and(|s| s.lock().is_ok_and(|s| !s.ended && !s.closed));
    if !alive {
        let shared = Arc::new(Mutex::new(Shared {
            input: VecDeque::new(),
            taps: Vec::new(),
            master: 0.0,
            closed: false,
            ended: false,
            last_feed: Instant::now(),
        }));
        t.insert(who, shared.clone());
        start(shared);
    }
    if let Some(s) = t.get(&who) {
        if let Ok(mut s) = s.lock() {
            s.taps = taps;
            s.master = master;
        }
    }
}

/// Un paquet de la voix de `who` (16 kHz) : pour ses haut-parleurs, s'il en a.
pub fn feed(who: u64, pcm: &[i16]) {
    let s = {
        let Ok(t) = table().lock() else { return };
        let Some(s) = t.get(&who) else { return };
        s.clone()
    };
    let Ok(mut g) = s.lock() else { return };
    if g.closed || g.ended {
        return;
    }
    g.input.extend(pcm.iter().map(|&v| f32::from(v) / 32768.0));
    let max = (MAX_QUEUE * RATE as f32) as usize;
    while g.input.len() > max {
        g.input.pop_front();
    }
    g.last_feed = Instant::now();
}

/// Seules les voix de `keep` passent encore par des haut-parleurs : les autres finissent.
pub fn keep_only(keep: &HashSet<u64>) {
    let Ok(mut t) = table().lock() else { return };
    t.retain(|who, s| {
        let Ok(mut g) = s.lock() else { return false };
        if g.ended {
            return false;
        }
        if !keep.contains(who) {
            g.closed = true;
            g.taps.clear();
            return false;
        }
        true
    });
}

/// La sortie son rouverte : les sources d'avant sont perdues.
pub fn forget_all() {
    if let Ok(mut t) = table().lock() {
        for s in t.values() {
            if let Ok(mut g) = s.lock() {
                g.ended = true;
            }
        }
        t.clear();
    }
}

/// Peigne avec amortissement (réverbération de Schroeder et Moorer, « Freeverb »).
struct Comb {
    buf: Vec<f32>,
    at: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            at: 0,
            store: 0.0,
        }
    }
    fn run(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.at];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.at] = x + self.store * feedback;
        self.at = (self.at + 1) % self.buf.len();
        out
    }
}

struct AllPass {
    buf: Vec<f32>,
    at: usize,
}

impl AllPass {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            at: 0,
        }
    }
    fn run(&mut self, x: f32) -> f32 {
        let b = self.buf[self.at];
        self.buf[self.at] = x + b * 0.5;
        self.at = (self.at + 1) % self.buf.len();
        b - x
    }
}

/// Réverbération stéréo d'une scène (≈ 1,2 s) : huit peignes et quatre passe-tout par côté,
/// les longueurs de Freeverb ramenées à 16 kHz, la droite un peu décalée (le son entoure).
pub struct Reverb {
    combs: [Vec<Comb>; 2],
    alls: [Vec<AllPass>; 2],
}

/// Longueurs (échantillons à 44,1 kHz) de Freeverb, et décalage de la droite.
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLS: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;
const FEEDBACK: f32 = 0.84;
const DAMP: f32 = 0.3;
/// Ce qui ramène l'énergie de la réverbération à celle de ce qui y entre (mesuré par l'essai
/// `the_reverb_keeps_the_energy_it_is_given`).
const REVERB_GAIN: f32 = 0.049;

impl Reverb {
    pub fn new() -> Self {
        let at = |n: usize| (n as f32 * RATE as f32 / 44_100.0).round() as usize;
        let side = |extra: usize| {
            (
                COMBS.iter().map(|&n| Comb::new(at(n + extra))).collect::<Vec<_>>(),
                ALLS.iter().map(|&n| AllPass::new(at(n + extra))).collect::<Vec<_>>(),
            )
        };
        let (l, la) = side(0);
        let (r, ra) = side(SPREAD);
        Self {
            combs: [l, r],
            alls: [la, ra],
        }
    }

    /// Un échantillon (mono) : la réverbération, gauche et droite.
    pub fn run(&mut self, x: f32) -> [f32; 2] {
        let mut out = [0.0; 2];
        for (side, o) in out.iter_mut().enumerate() {
            let mut s = 0.0;
            for c in &mut self.combs[side] {
                s += c.run(x, FEEDBACK, DAMP);
            }
            for a in &mut self.alls[side] {
                s = a.run(s);
            }
            *o = s * REVERB_GAIN;
        }
        out
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

/// L'état d'un haut-parleur dans la source : son retard (échantillons, rejoint doucement :
/// en marchant, un petit effet Doppler ; un saut au-delà d'un quart de seconde) et son
/// passe-bas.
#[derive(Clone, Copy, Default)]
struct TapState {
    delay: f32,
    low: f32,
    started: bool,
}

/// Échantillons de voix gardés pour les retards (une seconde : 96 blocs, c'est 0,28 s).
const RING: usize = 16_384;
/// Échantillons calculés d'un coup (10 ms) : la source ne prend le partage qu'une fois par bloc.
const BLOCK: usize = 160;

/// La voix d'un joueur par ses haut-parleurs, telle que l'entend celui qui écoute (16 kHz,
/// stéréo).
pub struct Source {
    shared: Arc<Mutex<Shared>>,
    ring: Vec<f32>,
    at: usize,
    state: Vec<TapState>,
    reverb: Reverb,
    out: Vec<f32>,
    next: usize,
    /// Blocs de suite presque silencieux (pour s'arrêter une fois la réverbération éteinte).
    quiet: usize,
}

impl Source {
    pub fn new(shared: Arc<Mutex<Shared>>) -> Self {
        Self {
            shared,
            ring: vec![0.0; RING],
            at: 0,
            state: Vec::new(),
            reverb: Reverb::new(),
            out: Vec::with_capacity(BLOCK * 2),
            next: 0,
            quiet: 0,
        }
    }

    /// Le bloc suivant (`false` : la source s'arrête).
    fn block(&mut self) -> bool {
        let (input, taps, master, stop) = {
            let Ok(mut s) = self.shared.lock() else { return false };
            let n = BLOCK.min(s.input.len());
            let input: Vec<f32> = s.input.drain(..n).collect();
            let idle = s.last_feed.elapsed() > Duration::from_secs_f32(IDLE_STOP);
            (input, s.taps.clone(), s.master, s.closed || idle)
        };
        if self.state.len() != taps.len() {
            self.state.resize(taps.len(), TapState::default());
        }
        self.out.clear();
        self.next = 0;
        let mut energy = 0.0f32;
        for i in 0..BLOCK {
            let x = input.get(i).copied().unwrap_or(0.0);
            self.ring[self.at] = x;
            let mut lr = [0.0f32; 2];
            let mut wet = 0.0f32;
            for (t, st) in taps.iter().zip(self.state.iter_mut()) {
                let want = (t.delay * RATE as f32).clamp(0.0, (RING - 2) as f32);
                if !st.started || (want - st.delay).abs() > 0.25 * RATE as f32 {
                    st.delay = want;
                    st.started = true;
                } else {
                    st.delay += (want - st.delay).clamp(-0.02, 0.02);
                }
                let back = st.delay;
                let k = back.floor() as usize;
                let f = back - back.floor();
                let i0 = (self.at + RING - k) % RING;
                let i1 = (self.at + RING - k - 1) % RING;
                let y = self.ring[i0] * (1.0 - f) + self.ring[i1] * f;
                let a = (-std::f32::consts::TAU * t.cutoff / RATE as f32).exp();
                st.low = a * st.low + (1.0 - a) * y;
                lr[0] += st.low * t.gain[0];
                lr[1] += st.low * t.gain[1];
                wet += st.low * t.send;
            }
            let r = self.reverb.run(wet);
            let l = (lr[0] + r[0]) * master;
            let rr = (lr[1] + r[1]) * master;
            energy += l * l + rr * rr;
            self.out.push(l.clamp(-1.0, 1.0));
            self.out.push(rr.clamp(-1.0, 1.0));
            self.at = (self.at + 1) % RING;
        }
        if stop && input.is_empty() && energy < 1e-7 {
            self.quiet += 1;
        } else {
            self.quiet = 0;
        }
        // Plus rien à dire, la réverbération éteinte (0,4 s de silence) : fini.
        if self.quiet > 40 {
            if let Ok(mut s) = self.shared.lock() {
                s.ended = true;
            }
            return false;
        }
        true
    }
}

impl Iterator for Source {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.next >= self.out.len() && !self.block() {
            return None;
        }
        let v = self.out[self.next];
        self.next += 1;
        Some(v)
    }
}

impl rodio::Source for Source {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Arc<Mutex<Shared>> {
        Arc::new(Mutex::new(Shared {
            input: VecDeque::new(),
            taps: Vec::new(),
            master: 1.0,
            closed: false,
            ended: false,
            last_feed: Instant::now(),
        }))
    }

    /// Un haut-parleur entendu de près, de loin, de côté : son retard est la distance à la
    /// vitesse du son ; à droite, plus fort à droite ; sa force suit la loi de la voix, deux
    /// fois plus loin ; la réverbération l'emporte passé la distance critique, et l'énergie
    /// totale reste la force ; l'air coupe les aigus au loin ; rien passé 96 blocs ou à 0 %.
    #[test]
    fn a_speaker_is_heard_with_its_delay_direction_and_room() {
        let ear = Vec3::ZERO;
        let right = Vec3::X;
        let near = tap(ear, right, Vec3::new(0.0, 0.0, -2.0), 0.5).unwrap();
        let far = tap(ear, right, Vec3::new(0.0, 0.0, -48.0), 0.5).unwrap();
        let side = tap(ear, right, Vec3::new(20.0, 0.0, 0.0), 0.5).unwrap();
        assert!((far.delay - 48.0 / 343.0).abs() < 1e-5);
        assert!((near.delay - 2.0 / 343.0).abs() < 1e-5);
        // Devant : autant à gauche qu'à droite ; à droite : surtout à droite.
        assert!((near.gain[0] - near.gain[1]).abs() < 1e-5);
        assert!(side.gain[1] > 0.99 * (side.gain[0].powi(2) + side.gain[1].powi(2)).sqrt());
        // La force (énergie directe + réverbérée) : celle de la loi de la voix, deux fois plus
        // loin ; au volume de 50 %, la voix au pied du haut-parleur.
        let force = |t: &Tap| (t.gain[0].powi(2) + t.gain[1].powi(2) + t.send.powi(2)).sqrt();
        assert!((force(&near) - (1.0 - 2.0 / 96.0)).abs() < 1e-4);
        assert!((force(&far) - 0.5).abs() < 1e-4);
        // Un peu de réverbération de près, plus que de son direct au loin.
        let dry = |t: &Tap| (t.gain[0].powi(2) + t.gain[1].powi(2)).sqrt();
        assert!(near.send < 0.25 * dry(&near));
        assert!(far.send > 4.0 * dry(&far));
        let critical = tap(ear, right, Vec3::new(0.0, 0.0, -CRITICAL), 0.5).unwrap();
        assert!((critical.send - dry(&critical)).abs() < 1e-4);
        // L'air : moins d'aigus au loin.
        assert!(near.cutoff > 7000.0 && far.cutoff < 5500.0 && far.cutoff > 4000.0);
        assert!(tap(ear, right, Vec3::new(0.0, 0.0, -96.5), 0.5).is_none());
        assert!(tap(ear, right, Vec3::new(0.0, 0.0, -5.0), 0.0).is_none());
        // Seuls les haut-parleurs à portée du micro (`SPEAKER_REACH`, la distance des machines
        // de la télé), les plus forts d'abord, 16 au plus.
        let mic = Vec3::new(0.0, 0.0, -30.0);
        let many: Vec<Vec3> = (0..40).map(|k| Vec3::new(k as f32 - 20.0, 0.0, -30.0)).collect();
        let t = taps(mic, ear, right, &many, 0.5);
        assert_eq!(t.len(), MAX_TAPS);
        assert!(t.windows(2).all(|w| force(&w[0]) >= force(&w[1]) - 1e-6));
        let away = [Vec3::new(0.0, 0.0, -30.0 - SPEAKER_REACH - 0.5)];
        assert!(taps(mic, ear, right, &away, 0.5).is_empty());
        let just_in = [Vec3::new(0.0, 0.0, -30.0 - SPEAKER_REACH + 0.5)];
        assert_eq!(taps(mic, ear, right, &just_in, 0.5).len(), 1);
    }

    /// (v388) Le son d'un écran : droit jusqu'à 48 blocs ; un haut-parleur à 16 blocs de lui le
    /// porte deux fois plus loin (jusqu'à 96 blocs de lui) ; deux haut-parleurs s'ajoutent comme
    /// en vrai (en énergie), jamais plus fort que l'écran tout près ; un haut-parleur trop loin
    /// de l'écran ne le diffuse pas.
    #[test]
    fn the_tv_is_heard_48_blocks_away_and_twice_as_far_through_a_speaker() {
        let tv = Vec3::ZERO;
        let ear = |d: f32| Vec3::new(d, 0.0, 0.0);
        assert!((tv_gain(ear(0.0), tv, &[]) - 1.0).abs() < 1e-6);
        assert!((tv_gain(ear(24.0), tv, &[]) - 0.5).abs() < 1e-6);
        assert_eq!(tv_gain(ear(48.0), tv, &[]), 0.0);
        assert_eq!(tv_gain(ear(90.0), tv, &[]), 0.0);
        // Un haut-parleur à 10 blocs de l'écran, du côté de celui qui écoute.
        let sp = [Vec3::new(10.0, 0.0, 0.0)];
        assert!((tv_gain(ear(58.0), tv, &sp) - 0.5).abs() < 1e-5, "à 48 du haut-parleur");
        assert!(tv_gain(ear(100.0), tv, &sp) > 0.05);
        assert_eq!(tv_gain(ear(106.0), tv, &sp), 0.0);
        // Deux haut-parleurs au même endroit : √2 fois plus fort, pas deux fois.
        let two = [sp[0], sp[0]];
        let (one, both) = (tv_gain(ear(70.0), tv, &sp), tv_gain(ear(70.0), tv, &two));
        assert!((both / one - 2f32.sqrt()).abs() < 1e-4);
        assert!(tv_gain(ear(1.0), tv, &two) <= 1.0);
        // (v394) Jusqu'à 32 blocs de l'écran, un haut-parleur le diffuse (16 avant) ; plus
        // loin, non. (v493) Ceux d'un micro : la même distance, celle où les machines se
        // relient à la télé (`machines::HEAR`) ; qui la change les change tous.
        assert!(tv_gain(ear(70.0), tv, &[Vec3::new(20.0, 0.0, 0.0)]) > 0.4);
        let h = crate::machines::HEAR;
        assert!(tv_gain(ear(70.0), tv, &[Vec3::new(h - 0.1, 0.0, 0.0)]) > 0.6);
        assert_eq!(tv_gain(ear(70.0), tv, &[Vec3::new(h + 0.2, 0.0, 0.0)]), 0.0);
        assert_eq!((SPEAKER_REACH, TV_SPEAKER_REACH), (h, h));
        assert_eq!(
            taps(
                Vec3::ZERO,
                ear(70.0),
                Vec3::X,
                &[Vec3::new(h - 0.1, 0.0, 0.0)],
                0.5
            )
            .len(),
            1
        );
        assert!(taps(
            Vec3::ZERO,
            ear(70.0),
            Vec3::X,
            &[Vec3::new(h + 0.2, 0.0, 0.0)],
            0.5
        )
        .is_empty());
    }

    /// (v388) Les haut-parleurs sont retrouvés dans les chunks chargés autour de la caméra
    /// (au milieu de leur bloc), pas plus loin que leur portée ; retirés, ils ne le sont plus.
    #[test]
    fn speakers_are_found_around_the_camera() {
        let mut w = World::new(1);
        for cx in -8..8 {
            for cz in -2..2 {
                w.insert_empty(ChunkPos { x: cx, z: cz });
            }
        }
        let sp = registry::registry().by_key("speaker").unwrap();
        w.set(3, 10, 4, sp);
        w.set(-100, 10, 4, sp);
        let mut s = Speakers::default();
        s.scan(&w, Vec3::new(0.0, 10.0, 0.0), 0.0);
        assert_eq!(s.found, vec![Vec3::new(3.5, 10.5, 4.5)]);
        assert_eq!(s.near(Vec3::new(10.0, 10.0, 4.0)).len(), 1);
        // (v493) Sa portée pour un micro : celle des machines (`machines::HEAR`).
        assert_eq!(
            s.near(Vec3::new(3.5 + SPEAKER_REACH - 1.0, 10.5, 4.5))
                .len(),
            1
        );
        assert!(s
            .near(Vec3::new(3.5 + SPEAKER_REACH + 1.0, 10.5, 4.5))
            .is_empty());
        w.set(3, 10, 4, minelib_world::BlockId::AIR);
        s.scan(&w, Vec3::new(0.0, 10.0, 0.0), 0.1);
        assert_eq!(s.found.len(), 1, "relevé deux fois par seconde seulement");
        s.scan(&w, Vec3::new(0.0, 10.0, 0.0), 0.5);
        assert!(s.found.is_empty());
    }

    /// Une impulsion par un haut-parleur à 34,3 blocs : elle arrive un dixième de seconde après
    /// (le retard), du côté où il est, suivie de sa réverbération qui s'éteint ; sans plus rien
    /// à dire, la source s'arrête.
    #[test]
    fn the_source_plays_each_speaker_late_and_from_its_side() {
        let s = shared();
        let t = tap(Vec3::ZERO, Vec3::X, Vec3::new(-34.3, 0.0, 0.0), 0.5).unwrap();
        {
            let mut g = s.lock().unwrap();
            g.taps = vec![t];
            g.input.extend(std::iter::once(1.0).chain(std::iter::repeat(0.0).take(319)));
        }
        let mut src = Source::new(s.clone());
        let mut left = Vec::new();
        let mut right = Vec::new();
        for _ in 0..(RATE as usize) {
            left.push(src.next().unwrap());
            right.push(src.next().unwrap());
        }
        // Le premier son direct : à 0,1 s (à un échantillon près), surtout à gauche.
        let first = left.iter().position(|v| v.abs() > 1e-3).unwrap();
        assert!((first as i32 - (RATE / 10) as i32).abs() <= 2, "{first}");
        assert!(left[first].abs() > 3.0 * right[first].abs());
        // Puis la réverbération, des deux côtés, qui s'éteint.
        let tail = |v: &[f32], a: usize, b: usize| v[a..b].iter().map(|x| x * x).sum::<f32>();
        let (early, late) = (tail(&right, 2000, 6000), tail(&right, 12000, 16000));
        assert!(early > 0.0 && late < early * 0.2, "{early} {late}");
        // Fermée : la queue finit, puis plus rien.
        s.lock().unwrap().closed = true;
        let mut n = 0;
        while src.next().is_some() {
            n += 1;
            assert!(n < 10 * RATE as usize, "elle ne s'arrête pas");
        }
        assert!(s.lock().unwrap().ended);
    }

    /// La réverbération rend à peu près l'énergie qu'on lui donne (`REVERB_GAIN`) : sa part
    /// (`Tap::send`) se lit comme une amplitude, comme le son direct.
    #[test]
    fn the_reverb_keeps_the_energy_it_is_given() {
        let mut r = Reverb::new();
        let mut seed = 0x1234_5678u32;
        let mut noise = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
        for i in 0..(RATE as usize * 4) {
            let x = noise() * 0.5;
            let y = r.run(x);
            if i > RATE as usize {
                e_in += f64::from(x * x);
                e_out += f64::from(y[0] * y[0] + y[1] * y[1]) / 2.0;
            }
        }
        let ratio = (e_out / e_in).sqrt();
        assert!((0.8..1.25).contains(&ratio), "{ratio}");
    }
}
