//! Sons du jeu (mode FPS) : tirs, rechargements, lunette. Enregistrements réels de la
//! « Free Firearm Sound Library » et bruitages d'OpenGameArt, tous sous licence CC0 (voir
//! `assets/sounds/CREDITS.txt`), découpés et convertis en Ogg Vorbis mono.
//!
//! La sortie audio vit dans son propre fil : `play` ne bloque jamais le jeu, et sans carte
//! son le jeu continue en silence.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use rodio::{Decoder, OutputStream, Sink, Source};

use crate::weapons::{Category, WEAPONS};

/// Un son à jouer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sfx {
    /// Tir de l'arme `i` (indice dans `WEAPONS`).
    Shot(usize),
    /// Début du rechargement de l'arme `i`.
    Reload(usize),
    /// Culasse ou pompe réarmée après le tir (AWP, SSG 08, fusils à pompe).
    Cycle,
    ScopeIn,
    ScopeOut,
    /// Détente sur chargeur vide.
    Dry,
    /// Couteau : coup dans le vide, coup sur un bloc.
    KnifeSwing,
    KnifeHit,
    /// Couteau qui touche un joueur.
    KnifeFlesh,
    /// Grenades : goupille, lancer, rebond, explosion, flash, fumée, verre du molotov, feu,
    /// faux tir du leurre.
    Pin,
    Throw,
    Bounce,
    He,
    /// (v372) L'explosion d'une grenade entendue de loin : son grondement sourd seulement.
    HeFar,
    Flash,
    Smoke,
    Molotov,
    Fire,
    Decoy,
    /// Arme `i` sortie (son propre à chaque arme), couteau sorti, grenade sortie.
    Draw(usize),
    DrawKnife,
    DrawNade,
    /// Une cartouche glissée dans un fusil à pompe.
    Shell,
    /// Fin de rechargement, chien du R8 qui se lève.
    ReloadEnd,
    Hammer,
    /// Bruit de pas (sol dur), un des six enregistrements pris à tour de rôle (pied
    /// gauche, pied droit).
    Step,
    /// Réception après une chute.
    Land,
    /// Cri de douleur (chute qui blesse), un des quatre à tour de rôle.
    Pain,
    /// Plongeon dans l'eau.
    Splash,
    /// Porte ou trappe ouverte (`true`) ou fermée.
    Door(bool),
    /// Barreaux d'une échelle qu'on grimpe ou descend à pleine vitesse.
    Ladder,
    /// (v177) Bip de la bombe posée (de plus en plus rapproché), et son explosion.
    BombBeep,
    BombBlast,
}

macro_rules! sounds {
    ($($n:literal),* $(,)?) => {
        &[$(($n, include_bytes!(concat!("../assets/sounds/", $n, ".ogg")) as &[u8])),*]
    };
}

static FILES: &[(&str, &[u8])] = sounds!(
    "bomb_beep",
    "bomb_explode",
    "step_1",
    "step_2",
    "step_3",
    "step_4",
    "step_5",
    "step_6",
    "land",
    "splash",
    "door_open",
    "door_close",
    "ladder",
    "pain_1",
    "pain_2",
    "pain_3",
    "pain_4",
    "shot_glock",
    "shot_usp",
    "shot_p2000",
    "shot_dualies",
    "shot_p250",
    "shot_fiveseven",
    "shot_tec9",
    "shot_cz75",
    "shot_deagle",
    "shot_r8",
    "shot_mac10",
    "shot_mp9",
    "shot_mp7",
    "shot_mp5sd",
    "shot_ump",
    "shot_p90",
    "shot_bizon",
    "shot_nova",
    "shot_xm1014",
    "shot_sawedoff",
    "shot_mag7",
    "shot_m249",
    "shot_negev",
    "shot_galil",
    "shot_famas",
    "shot_ak47",
    "shot_m4a4",
    "shot_m4a1s",
    "shot_sg553",
    "shot_aug",
    "shot_ssg08",
    "shot_awp",
    "shot_g3sg1",
    "shot_scar20",
    "reload_pistol",
    "reload_rifle",
    "reload_sniper",
    "pump",
    "draw_glock",
    "draw_usp",
    "draw_p2000",
    "draw_dualies",
    "draw_p250",
    "draw_fiveseven",
    "draw_tec9",
    "draw_cz75",
    "draw_deagle",
    "draw_r8",
    "draw_mac10",
    "draw_mp9",
    "draw_mp7",
    "draw_mp5sd",
    "draw_ump",
    "draw_p90",
    "draw_bizon",
    "draw_nova",
    "draw_xm1014",
    "draw_sawedoff",
    "draw_mag7",
    "draw_m249",
    "draw_negev",
    "draw_galil",
    "draw_famas",
    "draw_ak47",
    "draw_m4a4",
    "draw_m4a1s",
    "draw_sg553",
    "draw_aug",
    "draw_ssg08",
    "draw_awp",
    "draw_g3sg1",
    "draw_scar20",
    "draw_knife",
    "draw_nade",
    "knife_swing2",
    "scope_in",
    "scope_out",
    "dry",
    "knife_swing",
    "knife_hit",
    "knife_flesh",
    "shell",
    "pin",
    "throw",
    "bounce",
    "he_1",
    "he_2",
    "he_3",
    "he_4",
    "he_far_1",
    "he_far_2",
    "flash",
    "smoke",
    "molotov",
    "fire",
    "reload_end",
    "hammer",
);

/// Nom de fichier du son de tir d'une arme.
fn shot_file(name: &str) -> &'static str {
    match name {
        "Glock-18" => "shot_glock",
        "USP-S" => "shot_usp",
        "P2000" => "shot_p2000",
        "Dual Berettas" => "shot_dualies",
        "P250" => "shot_p250",
        "Five-SeveN" => "shot_fiveseven",
        "Tec-9" => "shot_tec9",
        "CZ75-Auto" => "shot_cz75",
        "Desert Eagle" => "shot_deagle",
        "R8 Revolver" => "shot_r8",
        "MAC-10" => "shot_mac10",
        "MP9" => "shot_mp9",
        "MP7" => "shot_mp7",
        "MP5-SD" => "shot_mp5sd",
        "UMP-45" => "shot_ump",
        "P90" => "shot_p90",
        "PP-Bizon" => "shot_bizon",
        "Nova" => "shot_nova",
        "XM1014" => "shot_xm1014",
        "Sawed-Off" => "shot_sawedoff",
        "MAG-7" => "shot_mag7",
        "M249" => "shot_m249",
        "Negev" => "shot_negev",
        "Galil AR" => "shot_galil",
        "FAMAS" => "shot_famas",
        "AK-47" => "shot_ak47",
        "M4A4" => "shot_m4a4",
        "M4A1-S" => "shot_m4a1s",
        "SG 553" => "shot_sg553",
        "AUG" => "shot_aug",
        "SSG 08" => "shot_ssg08",
        "AWP" => "shot_awp",
        "G3SG1" => "shot_g3sg1",
        "SCAR-20" => "shot_scar20",
        _ => "shot_glock",
    }
}

/// Son de l'arme sortie : même nom que le tir, préfixe `draw_`.
fn draw_file(name: &str) -> &'static str {
    let shot = shot_file(name);
    FILES
        .iter()
        .find(|f| f.0.strip_prefix("draw_") == shot.strip_prefix("shot_"))
        .map_or("draw_glock", |f| f.0)
}

/// Fichier et volume d'un son.
fn file_of(sfx: Sfx) -> (&'static str, f32) {
    match sfx {
        // Les tirs dominent nettement les pas (comme dans CS).
        Sfx::Shot(i) => (shot_file(WEAPONS[i].name), 1.0),
        Sfx::Reload(i) => {
            let d = &WEAPONS[i];
            let f = if d.category == Category::Pistol {
                "reload_pistol"
            } else if d.pellets > 1 {
                "pump"
            } else if d.scope.len() > 1 {
                "reload_sniper"
            } else {
                "reload_rifle"
            };
            (f, 0.7)
        }
        Sfx::Cycle => ("pump", 0.6),
        Sfx::ScopeIn => ("scope_in", 0.7),
        Sfx::ScopeOut => ("scope_out", 0.7),
        Sfx::Dry => ("dry", 0.6),
        Sfx::KnifeSwing => {
            // Deux coups dans le vide différents, en alternance.
            static ALT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let alt = ALT.fetch_xor(true, std::sync::atomic::Ordering::Relaxed);
            (if alt { "knife_swing2" } else { "knife_swing" }, 0.6)
        }
        Sfx::KnifeHit => ("knife_hit", 0.7),
        Sfx::KnifeFlesh => ("knife_flesh", 0.9),
        Sfx::Pin => ("pin", 0.6),
        Sfx::Throw => ("throw", 0.5),
        Sfx::Bounce => ("bounce", 0.5),
        // (v372) Quatre explosions différentes, jamais deux fois la même de suite (et chacune
        // à une hauteur un peu différente : `pitch_spread`) ; de loin, deux grondements.
        Sfx::He => {
            const NEAR: [&str; 4] = ["he_1", "he_2", "he_3", "he_4"];
            static LAST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            (NEAR[next_variant(&LAST, NEAR.len())], 1.0)
        }
        Sfx::HeFar => {
            const FAR: [&str; 2] = ["he_far_1", "he_far_2"];
            static LAST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            (FAR[next_variant(&LAST, FAR.len())], 1.0)
        }
        Sfx::Flash => ("flash", 0.9),
        Sfx::Smoke => ("smoke", 0.5),
        Sfx::Molotov => ("molotov", 0.8),
        Sfx::Fire => ("fire", 0.45),
        Sfx::Decoy => ("shot_p2000", 0.5),
        Sfx::Draw(i) => (draw_file(WEAPONS[i].name), 0.6),
        Sfx::DrawKnife => ("draw_knife", 0.7),
        Sfx::DrawNade => ("draw_nade", 0.6),
        Sfx::ReloadEnd => ("reload_end", 0.55),
        Sfx::Hammer => ("hammer", 0.6),
        Sfx::Shell => ("shell", 0.7),
        Sfx::Step => {
            // Jamais deux fois le même pas de suite.
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            const STEPS: [&str; 6] = ["step_1", "step_2", "step_3", "step_4", "step_5", "step_6"];
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            (STEPS[n % 6], 0.2)
        }
        Sfx::Land => ("land", 0.5),
        // (v247) « Tomber dans l'eau : réduis-le de 25 % » (0,8 avant).
        Sfx::Splash => ("splash", 0.6),
        Sfx::Door(true) => ("door_open", 0.8),
        Sfx::Door(false) => ("door_close", 0.8),
        Sfx::Ladder => ("ladder", 0.7),
        Sfx::BombBeep => ("bomb_beep", 0.35),
        Sfx::BombBlast => ("bomb_explode", 1.0),
        Sfx::Pain => {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            const PAINS: [&str; 4] = ["pain_1", "pain_2", "pain_3", "pain_4"];
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            (PAINS[n % 4], 0.8)
        }
    }
}

/// (v372) Une variante d'un son parmi `n`, tirée au hasard, jamais celle d'avant (`last` : la
/// dernière jouée, propre à ce son).
fn next_variant(last: &std::sync::atomic::AtomicUsize, n: usize) -> usize {
    use std::sync::atomic::Ordering;
    static SEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x9e37_79b9);
    let mut s = SEED.load(Ordering::Relaxed);
    s ^= s << 13;
    s ^= s >> 17;
    s ^= s << 5;
    SEED.store(s, Ordering::Relaxed);
    let prev = last.load(Ordering::Relaxed) % n;
    // Un pas de 1 à n − 1 depuis la précédente : une autre, toujours.
    let k = (prev + 1 + (s as usize) % (n - 1).max(1)) % n;
    last.store(k, Ordering::Relaxed);
    k
}

/// (v217) Variation de hauteur d'un son à chaque fois qu'il est joué, au plus (demi-tons, de
/// part et d'autre) : le même son répété (pas, tirs en rafale, rebonds) ne sonne plus comme
/// un disque rayé. Rien sur le bip de la bombe (un signal que l'on compte) ni sur la lunette.
fn pitch_spread(sfx: Sfx) -> f32 {
    match sfx {
        Sfx::BombBeep | Sfx::ScopeIn | Sfx::ScopeOut => 0.0,
        Sfx::Shot(_) | Sfx::Decoy | Sfx::Dry => 0.4,
        Sfx::Reload(_)
        | Sfx::ReloadEnd
        | Sfx::Draw(_)
        | Sfx::DrawKnife
        | Sfx::DrawNade
        | Sfx::Cycle
        | Sfx::Shell
        | Sfx::Hammer
        | Sfx::Fire
        | Sfx::BombBlast => 0.5,
        Sfx::Pin | Sfx::Throw | Sfx::Pain => 0.7,
        Sfx::He | Sfx::HeFar => 1.4,
        Sfx::Flash | Sfx::Smoke | Sfx::Molotov | Sfx::Door(_) => 0.8,
        Sfx::KnifeSwing | Sfx::KnifeHit | Sfx::KnifeFlesh | Sfx::Land | Sfx::Splash => 1.0,
        Sfx::Bounce | Sfx::Ladder => 1.2,
        Sfx::Step => 1.5,
    }
}

/// (v219) Variation de hauteur du tonnerre, de part et d'autre (demi-tons).
const THUNDER_SPREAD: f32 = 1.5;
/// (v219) Variation de hauteur du « pop » d'un objet ramassé (demi-tons).
const PICKUP_SPREAD: f32 = 4.0;
/// (v219) Volume du « pop » d'un objet ramassé.
const PICKUP_VOLUME: f32 = 0.35;

/// (v219) Une boucle lue sans fin, à une vitesse qui ondule lentement (deux sinus de
/// périodes 13 s et 7,3 s, ± un demi-ton en tout) : pas de raccord (la boucle se referme
/// sur elle-même), et la même boucle ne se reconnaît plus d'un tour à l'autre.
struct Wobble {
    buf: Vec<i16>,
    rate: u32,
    pos: f64,
    t: f64,
    phase: f64,
}

impl Wobble {
    fn new(buf: Vec<i16>, rate: u32, phase: f32) -> Self {
        Self {
            buf,
            rate,
            pos: 0.0,
            t: 0.0,
            phase: phase as f64 * std::f64::consts::PI,
        }
    }

    /// Vitesse de lecture au temps `t` (s).
    fn rate_at(&self, t: f64) -> f64 {
        use std::f64::consts::TAU;
        let semi = 0.32 * (t * TAU / 13.0 + self.phase).sin()
            + 0.18 * (t * TAU / 7.3 + 1.0 + self.phase).sin();
        2f64.powf(semi / 12.0)
    }
}

impl Iterator for Wobble {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        let n = self.buf.len();
        if n < 2 {
            return None;
        }
        let i = self.pos as usize % n;
        let f = self.pos - self.pos.floor();
        let (a, b) = (self.buf[i] as f64, self.buf[(i + 1) % n] as f64);
        let v = a + (b - a) * f;
        self.pos = (self.pos + self.rate_at(self.t)) % n as f64;
        self.t += 1.0 / self.rate as f64;
        Some(v as i16)
    }
}

impl rodio::Source for Wobble {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        1
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// (v220) Crépitement électrique sans fin et jamais pareil (la Foudre de Zeus tenue). (v222)
/// Sourd, étouffé, demandé par Viendax (« un truc qui crépite plus sourdement ») : des
/// claquements graves (bruit filtré passe-bas de 400 à 1 600 Hz et un petit coup sourd de 55
/// à 135 Hz, 5 à 16 ms), parfois en rafale ; de temps en temps un grésillement étouffé (bruit
/// sous 350 à 700 Hz, 50 à 180 ms) ou un ronflement (dents de scie graves, 70 à 160 Hz, qui
/// tombent d'une demi-octave en 60 à 150 ms) ; le tout sous un passe-bas à 1 800 Hz. Avant :
/// des claquements secs de bruit blanc et des « zaps » aigus (centre du spectre vers 5 kHz,
/// 400 Hz maintenant). Instants, forces, hauteurs et filtres tirés au hasard à chaque fois :
/// rien ne se répète (règle des sons du jeu : voir `claude/sons.md` du projet).
pub struct Crackle {
    rng: u64,
    sparks: Vec<Spark>,
    /// Échantillons avant le prochain claquement, et avant le prochain grésillement ou
    /// ronflement ; claquements encore à venir dans la rafale en cours.
    next_click: u32,
    next_buzz: u32,
    burst: u32,
    /// Passe-bas (deux pôles) du tout : étouffé.
    lp1: f32,
    lp2: f32,
}

#[derive(Clone, Copy)]
struct Spark {
    /// 0 claquement, 1 grésillement, 2 ronflement.
    kind: u8,
    age: u32,
    len: u32,
    amp: f32,
    /// Coefficient de son passe-bas (deux pôles, `lp` et `lp2`).
    cut: f32,
    /// Claquement : hauteur du coup sourd et sa part ; ronflement : hauteur de départ.
    freq: f32,
    mix: f32,
    phase: f32,
    lp: f32,
    lp2: f32,
}

/// Coefficient d'un passe-bas d'un pôle coupant à `hz`.
fn lowpass(hz: f32) -> f32 {
    1.0 - (-std::f32::consts::TAU * hz / synth::RATE as f32).exp()
}

impl Crackle {
    pub fn new(seed: u64) -> Self {
        let mut c = Self {
            rng: seed | 1,
            sparks: Vec::new(),
            next_click: 0,
            next_buzz: 0,
            burst: 0,
            lp1: 0.0,
            lp2: 0.0,
        };
        c.next_click = c.between(300, 2_500);
        c.next_buzz = c.between(6_000, 24_000);
        c
    }

    fn next_u64(&mut self) -> u64 {
        // xorshift64*.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Au hasard dans 0..1.
    fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Nombre d'échantillons au hasard dans `a..b`.
    fn between(&mut self, a: u32, b: u32) -> u32 {
        a + (self.unit() * (b - a) as f32) as u32
    }

    fn noise(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }

    fn spark(&mut self, kind: u8) {
        let ms = synth::RATE / 1000;
        let mut s = Spark {
            kind,
            age: 0,
            len: 0,
            amp: 0.0,
            cut: 0.0,
            freq: 0.0,
            mix: 0.0,
            phase: 0.0,
            lp: 0.0,
            lp2: 0.0,
        };
        match kind {
            0 => {
                s.len = self.between(5 * ms, 16 * ms);
                s.amp = 0.3 + 0.7 * self.unit();
                s.cut = lowpass(400.0 * 2f32.powf(self.unit() * 2.0));
                s.freq = 55.0 * 2f32.powf(self.unit() * 1.3);
                s.mix = 0.05 + 0.2 * self.unit();
            }
            1 => {
                s.len = self.between(50 * ms, 180 * ms);
                s.amp = 0.15 + 0.25 * self.unit();
                s.cut = lowpass(350.0 * 2f32.powf(self.unit()));
            }
            _ => {
                s.len = self.between(60 * ms, 150 * ms);
                s.amp = 0.15 + 0.2 * self.unit();
                s.cut = lowpass(600.0);
                s.freq = 70.0 * 2f32.powf(self.unit() * 1.2);
            }
        }
        if self.sparks.len() < 24 {
            self.sparks.push(s);
        }
    }
}

/// Bruit filtré par deux pôles de coefficient `a` : son écart-type est à peu près
/// 0,29·√a ; ramené à 0,72 (le bruit blanc de départ est à 0,58).
const NOISE_LEVEL: f32 = 2.5;

impl Iterator for Crackle {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        // Claquements : un à la fois (15 à 120 ms d'écart), ou une rafale de 3 à 6
        // rapprochés (3 à 12 ms).
        if self.next_click == 0 {
            self.spark(0);
            if self.burst > 0 {
                self.burst -= 1;
                self.next_click = self.between(90, 380);
            } else if self.unit() < 0.2 {
                self.burst = self.between(2, 5);
                self.next_click = self.between(90, 380);
            } else {
                self.next_click = self.between(480, 3_800);
            }
        }
        self.next_click -= 1;
        if self.next_buzz == 0 {
            let rumble = self.unit() < 0.45;
            self.spark(if rumble { 2 } else { 1 });
            self.next_buzz = self.between(12_000, 48_000);
        }
        self.next_buzz -= 1;
        let mut v = 0.0f32;
        let mut sparks = std::mem::take(&mut self.sparks);
        for sp in &mut sparks {
            let u = sp.age as f32 / sp.len.max(1) as f32;
            let a = sp.cut;
            let x = if sp.kind == 2 {
                // Dents de scie graves qui tombent d'une demi-octave.
                let f = sp.freq * 2f32.powf(-0.5 * u);
                sp.phase = (sp.phase + f / synth::RATE as f32).fract();
                sp.phase * 2.0 - 1.0
            } else {
                self.noise()
            };
            sp.lp += a * (x - sp.lp);
            sp.lp2 += a * (sp.lp - sp.lp2);
            v += match sp.kind {
                0 => {
                    // Montée d'un tiers de milliseconde (pas de clic sec), baisse
                    // exponentielle ; un coup sourd qui descend un peu dessous.
                    let env = (sp.age as f32 / 12.0).min(1.0) * (-4.5 * u).exp();
                    let f = sp.freq * (1.0 - 0.35 * u);
                    sp.phase = (sp.phase + f / synth::RATE as f32).fract();
                    let thump = (std::f32::consts::TAU * sp.phase).sin() * (-6.0 * u).exp();
                    let n = sp.lp2 * NOISE_LEVEL / a.sqrt();
                    sp.amp * (n * (1.0 - sp.mix) + thump * sp.mix) * env
                }
                1 => {
                    let env = (std::f32::consts::PI * u).sin();
                    sp.amp * sp.lp2 * NOISE_LEVEL / a.sqrt() * env
                }
                _ => sp.amp * sp.lp2 * 1.4 * (1.0 - u) * (1.0 - u),
            };
            sp.age += 1;
        }
        sparks.retain(|sp| sp.age < sp.len);
        self.sparks = sparks;
        // Étouffé (passe-bas à 1 800 Hz), et jamais saturé.
        let g = lowpass(1_800.0);
        self.lp1 += g * (v - self.lp1);
        self.lp2 += g * (self.lp1 - self.lp2);
        Some(((self.lp2 * 0.55).tanh() * 0.8 * i16::MAX as f32) as i16)
    }
}

impl rodio::Source for Crackle {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        1
    }
    fn sample_rate(&self) -> u32 {
        synth::RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// (v220) Éclairs tenus qui crépitent cette image (le sien, ceux des autres joueurs à moins
/// de `ZEUS_HEAR` blocs) : chacun sa boucle sans fin (`Crackle`), qui vient de sa direction
/// (oreille gauche ou droite) et dont le volume suit sa distance. Une liste vide arrête tout.
pub fn crackles(list: Vec<CrackleAt>) {
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Cmd {
                file: "",
                volume: 0.0,
                delay: 0.0,
                speed: 1.0,
                voice: None,
                reopen: false,
                pcm: None,
                rain: None,
                crackle: Some(list),
                weather: false,
                pa: None,
            });
        }
    }
}

/// (v220) Portée (blocs) du crépitement d'un éclair tenu, et son volume à `d` blocs (1
/// tout près, 0 à la portée).
pub const ZEUS_HEAR: f32 = 10.0;

pub fn crackle_gain(d: f32) -> f32 {
    let x = (1.0 - d / ZEUS_HEAR).clamp(0.0, 1.0);
    x * x
}

/// (v219) Objet ramassé : un petit « pop » calculé (voir `synth::pop`), plus ou moins aigu
/// à chaque fois.
pub fn pickup() {
    if master() <= 0.0 {
        return;
    }
    static POP: OnceLock<(Vec<i16>, u32)> = OnceLock::new();
    let (pcm, rate) = POP.get_or_init(synth::pop).clone();
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Cmd {
                file: "",
                volume: PICKUP_VOLUME,
                delay: 0.0,
                speed: 2f32.powf(PICKUP_SPREAD * jitter() / 12.0),
                voice: None,
                reopen: false,
                pcm: Some((pcm, rate)),
                rain: None,
                crackle: None,
                weather: false,
                pa: None,
            });
        }
    }
}

/// (v226) Personnage caché trouvé (foule d'essai) : un petit air calculé (voir
/// `synth::found`), tiré à chaque fois (forme, tempo, timbre, tonalité) : jamais deux fois
/// le même.
pub fn found() {
    if master() <= 0.0 {
        return;
    }
    let seed = ((jitter() + 1.0) * 1e6) as u32 | 1;
    // (v436) Calculé sur le fil des sons calculés (`synth_then`), plus sur celui des images.
    synth_then(move || synth::found(seed), FOUND_VOLUME, 1.0, 0.0);
}

/// (v226) Volume du petit air du personnage caché trouvé.
const FOUND_VOLUME: f32 = 0.4;

/// (v247) Un son calculé, joué une fois à `volume` (× le volume du jeu), à la vitesse `speed`
/// (hauteur et durée), (v281) dans `delay` secondes.
///
/// (v436) « Vise 175 FPS au plus bas » : il est calculé sur un fil à part (grognement et morsure
/// de L'Évidé, coup et décharge de l'éclair, seau, souffle, grésillement, petit air), puis
/// envoyé à la sortie du son comme avant. Sur le fil des images, la voix de L'Évidé (une à deux
/// secondes d'échantillons, trois filtres et plusieurs sinus à chacun) prenait 8 à 25 ms d'un
/// coup, toutes les 6 à 14 s par monstre : la plupart des chutes de la scène de soirée la nuit
/// (« jeu : dont gore » au journal du 30 novembre, 6 h 53). Le tirage du son (graine, hauteur)
/// reste fait ici, dans le même ordre ; rien n'est calculé pour un son qui ne s'entendrait pas
/// (mêmes conditions qu'avant). Le délai compte le temps du calcul.
fn synth_then(make: impl FnOnce() -> (Vec<i16>, u32) + Send + 'static, volume: f32, speed: f32, delay: f32) {
    if master() <= 0.0 || volume <= 0.0 || muet() {
        return;
    }
    let Some(tx) = sender().and_then(|tx| tx.lock().ok().map(|t| t.clone())) else {
        return;
    };
    let asked = std::time::Instant::now();
    let job = move || {
        let (pcm, rate) = make();
        let _ = tx.send(Cmd {
            file: "",
            volume,
            delay: (delay - asked.elapsed().as_secs_f32()).max(0.0),
            speed,
            voice: None,
            reopen: false,
            pcm: Some((pcm, rate)),
            rain: None,
            crackle: None,
            weather: false,
            pa: None,
        });
    };
    type Job = Box<dyn FnOnce() + Send>;
    static WORKER: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (wtx, wrx) = channel::<Job>();
        std::thread::Builder::new()
            .name("sons calculés".into())
            .spawn(move || {
                minelib_platform::lower_thread_priority();
                for job in wrx {
                    job();
                }
            })
            .ok()
            .map(|_| Mutex::new(wtx))
    });
    match worker.as_ref().and_then(|w| w.lock().ok()) {
        Some(w) => {
            let _ = w.send(Box::new(job));
        }
        // Pas de fil (refusé par le système) : calculé ici, comme avant.
        None => job(),
    }
}

/// (v247) Graine au hasard pour un son calculé à chaque fois (jamais deux fois le même).
fn fresh_seed() -> u32 {
    ((jitter() + 1.0) * 1e6) as u32 | 1
}

/// (v247) « Peut-être un autre bruit pour quand on tape avec l'éclair de 8 blocs max » : l'arc
/// court de la Foudre de Zeus sans charge ne tonne plus, il grésille et claque (décharge
/// électrique), tiré à chaque fois. (v266) « Change le son de l'éclair à 8 blocs, mais un son
/// d'éclair, pas celui qu'on a déjà : un petit coup sec » : le claquement bref d'un éclair tout
/// proche (`synth::crack`). (v281) « Pour l'éclair à 8 blocs quand il n'est pas chargé, change le
/// son par un truc plus impressionnant » : une vraie décharge, d'un peu plus d'une seconde
/// (`synth::arc_blast`), tirée à chaque fois. `distance` : blocs entre son bout et nos
/// oreilles (le nôtre en entier ; celui d'un autre joueur, au loin, s'entend moins : `arc_gain`).
pub fn zeus_arc(distance: f32) {
    let seed = fresh_seed();
    synth_then(move || synth::arc_blast(seed), ARC_VOLUME * arc_gain(distance), 2f32.powf(1.5 * jitter() / 12.0), 0.0);
}

/// (v281) « Le son actuel, mets-le 10 % plus fort et joue-le quand on touche un joueur, un PNJ
/// ou un monstre avec l'éclair de 8 blocs ou avec l'éclair chargé » : le coup sec d'un éclair
/// tout proche (`synth::crack`, le son du petit éclair des v266 à v274), tiré à chaque fois, à
/// 1,1 fois son volume d'alors. `distance` : blocs entre le coup et nos oreilles (0 : notre
/// coup, entendu en entier où qu'il tombe) ; `delay` : il part après l'arc (s).
pub fn zeus_hit(distance: f32, delay: f32) {
    zeus_hit_at(distance, delay, 1.0);
}

/// (v355) Le coup qui touche de l'arc court (l'éclair de 8 blocs) : 15 % plus fort.
pub fn zeus_arc_hit(distance: f32, delay: f32) {
    zeus_hit_at(distance, delay, ARC_HIT_BOOST);
}

fn zeus_hit_at(distance: f32, delay: f32, boost: f32) {
    let seed = fresh_seed();
    let volume = HIT_VOLUME * boost * arc_gain(distance);
    synth_then(move || synth::crack(seed), volume, 2f32.powf(1.5 * jitter() / 12.0), delay);
}

/// (v281) Ce qu'il reste d'un éclair de la Foudre de Zeus entendu à `d` blocs : tout jusqu'à
/// 10 blocs (ce qu'on frappe soi-même), puis comme 10 ÷ d (la moitié à 20 blocs, un dixième à
/// 100).
pub fn arc_gain(d: f32) -> f32 {
    10.0 / d.max(10.0)
}

/// (v247) Volume de l'arc court : 0,75 × celui du tonnerre qu'il faisait (40 blocs : 0,73).
/// (v281) Celui du coup sec qu'il faisait, devenu celui du coup qui touche.
const ZAP_VOLUME: f32 = 0.55;
/// (v281) Le coup qui touche : 10 % plus fort que lui.
const HIT_VOLUME: f32 = ZAP_VOLUME * 1.1;
/// (v355) « Augmente le bruit de hit avec l'éclair de 8 blocs de 15 % » : le coup qui touche
/// de l'arc court (pas celui de l'éclair chargé).
const ARC_HIT_BOOST: f32 = 1.15;

/// (v355) Les bruits des autres (joueurs, PNJ), entendus de plus en plus bas avec la
/// distance, jusqu'à rien à `HEAR_RANGE` blocs (demande du propriétaire : 64 blocs).
pub const HEAR_RANGE: f32 = 64.0;
/// (v355) En partie FPS, la portée des pas de Counter-Strike (1 100 unités, ~28 m), en blocs
/// arrondis.
pub const HEAR_RANGE_FPS: f32 = 28.0;

/// (v355) Ce qu'il reste d'un bruit entendu à `d` blocs, pour une portée `range` : tout de
/// près, puis de moins en moins (au carré), et rien au-delà de la portée.
pub fn distance_gain(d: f32, range: f32) -> f32 {
    let k = (1.0 - d.max(0.0) / range.max(1.0)).clamp(0.0, 1.0);
    k * k
}
/// (v281) La décharge du petit éclair : plus longue et plus pleine que le coup sec (elle sonne
/// plus fort à volume égal), un peu au-dessus de lui.
const ARC_VOLUME: f32 = 0.6;

/// (v281) Seau qui se remplit (`fill`) ou qu'on vide, d'eau ou de lave (`lava`) :
/// `synth::bucket`, tiré à chaque fois (jamais deux fois le même).
pub fn bucket(fill: bool, lava: bool) {
    let seed = fresh_seed();
    synth_then(move || synth::bucket(seed, fill, lava), BUCKET_VOLUME, 2f32.powf(1.5 * jitter() / 12.0), 0.0);
}

/// (v281) Volume du seau.
const BUCKET_VOLUME: f32 = 0.45;

/// (v498) La scie qui taille un bloc : « un bruit de scie sympa aussi, et court », « variés si
/// possible », « de la même scie » (Viendax) : deux ou trois coups de lame (`synth::saw`),
/// tirés à chaque fois, la même scie (son timbre ne change pas). `distance` : blocs entre la
/// scie et nos oreilles.
pub fn saw(distance: f32) {
    let seed = fresh_seed();
    let gain = SAW_VOLUME / (1.0 + (distance.max(0.0) / 8.0).powi(2));
    synth_then(
        move || synth::saw(seed),
        gain,
        2f32.powf(0.8 * jitter() / 12.0),
        0.0,
    );
}

/// (v498) Volume de la scie, tout près.
const SAW_VOLUME: f32 = 0.5;

/// (v269) Morsure de L'Évidé, la sienne comme la nôtre : « un bruit de morsure gélatineuse, à
/// 40 % » ; calculée à chaque fois (`synth::squelch`) : jamais deux fois la même. `distance` :
/// blocs entre la morsure et nos oreilles.
pub fn jelly_bite(distance: f32) {
    let seed = fresh_seed();
    synth_then(move || synth::squelch(seed), JELLY_BITE_VOLUME * mob_gain(distance), 2f32.powf(2.0 * jitter() / 12.0), 0.0);
}

/// (v269) La voix de L'Évidé : « un grognement ou un rire, assez régulièrement, à 80 % » ;
/// calculée à chaque fois (`synth::growl`).
pub fn evide_voice(distance: f32) {
    let seed = fresh_seed();
    synth_then(move || synth::growl(seed), EVIDE_VOICE_VOLUME * mob_gain(distance), 2f32.powf(1.5 * jitter() / 12.0), 0.0);
}

/// (v269) Volumes de la morsure gélatineuse et de la voix de L'Évidé, tout près.
const JELLY_BITE_VOLUME: f32 = 0.4;
const EVIDE_VOICE_VOLUME: f32 = 0.8;

/// (v269) Ce qu'il reste du bruit d'un monstre à `d` blocs : la moitié à 10 blocs, un
/// dixième à 30, presque rien à 50 (sa portée de vue).
/// (v445) « J'entends le son de L'Évidé trop fort quand il est à mi-distance ou plus »
/// (Viendax, 5 décembre) : jusqu'à 10 blocs rien ne change (la moitié à 10) ; au-delà, deux
/// fois moins en plus tous les 10 blocs (`MOB_HALF_EVERY`). À 20 blocs : 10 % au lieu de 20 %
/// (−20 dB au lieu de −14) ; à 30 : 2,5 % au lieu de 10 % (−32 dB au lieu de −20) ; à 40 :
/// 0,7 % au lieu de 6 % (−43 dB au lieu de −25) ; plus rien à `MOB_SILENT` (48 blocs, au lieu
/// de 64). Sa voix et sa morsure (et celles du nôtre), pas les autres bruits.
pub fn mob_gain(d: f32) -> f32 {
    let d = d.max(0.0);
    if d >= MOB_SILENT {
        return 0.0;
    }
    let near = 1.0 / (1.0 + (d / 10.0).powi(2));
    near * 0.5f32.powf(((d - 10.0) / MOB_HALF_EVERY).max(0.0))
}

/// (v445) Au-delà de 10 blocs, le bruit d'un monstre baisse de moitié en plus tous les tant
/// de blocs.
const MOB_HALF_EVERY: f32 = 10.0;
/// (v445) Un monstre ne s'entend plus du tout à partir d'ici (blocs).
const MOB_SILENT: f32 = 48.0;

/// (v247) « Mets un son quand on lâche les objets aussi » : un petit souffle d'objet lancé
/// (`synth::toss`), tiré à chaque fois.
pub fn toss() {
    let seed = fresh_seed();
    synth_then(move || synth::toss(seed), TOSS_VOLUME, 2f32.powf(2.0 * jitter() / 12.0), 0.0);
}

/// (v247) Volume du souffle d'un objet lancé.
const TOSS_VOLUME: f32 = 0.3;

/// (v247) Un objet tombé dans la lave brûle : grésillement et petits craquements
/// (`synth::sizzle`), tirés à chaque fois ; `gain` : selon la distance.
pub fn burn(gain: f32) {
    let seed = fresh_seed();
    synth_then(move || synth::sizzle(seed), BURN_VOLUME * gain.clamp(0.0, 1.0), 2f32.powf(2.0 * jitter() / 12.0), 0.0);
}

/// (v247) Volume d'un objet qui brûle dans la lave, tout près.
const BURN_VOLUME: f32 = 0.45;

/// (v217) Nombre au hasard entre −1 et 1 (xorshift, pour la hauteur des sons).
fn jitter() -> f32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(0);
    let mut x = STATE.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
            | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

/// (v217) Vitesse de lecture d'un `sfx` (hauteur et durée) : 1 à ± `pitch_spread` demi-tons.
fn pitch_of(sfx: Sfx) -> f32 {
    2f32.powf(pitch_spread(sfx) * jitter() / 12.0)
}

/// Après le tir, l'arme réarme-t-elle à la main (culasse, pompe) ?
pub fn cycles_after_shot(i: usize) -> bool {
    matches!(WEAPONS[i].name, "AWP" | "SSG 08" | "Nova" | "Sawed-Off")
}

struct Cmd {
    file: &'static str,
    volume: f32,
    delay: f32,
    /// (v217) Vitesse de lecture (hauteur), 1 : telle quelle.
    speed: f32,
    /// Chat vocal : (joueur, échantillons 16 kHz mono) au lieu d'un son du jeu.
    voice: Option<(u64, Vec<i16>)>,
    /// La sortie son choisie a changé : elle est rouverte.
    reopen: bool,
    /// (v216) Son calculé (tonnerre) : échantillons mono et leur cadence, au lieu d'un
    /// fichier.
    pcm: Option<(Vec<i16>, u32)>,
    /// (v216) Volume de la pluie (son de fond en boucle ; 0 : silence).
    rain: Option<f32>,
    /// (v220) Crépitements des Foudres de Zeus tenues (voir `crackles`).
    crackle: Option<Vec<CrackleAt>>,
    /// (v281) Son calculé de la météo (tonnerre) : au volume de la météo, il se tait dans les
    /// menus et quand on quitte la partie. Les autres sons calculés (objet ramassé, Foudre de
    /// Zeus, L'Évidé, seau…) sont au seul volume du jeu (avant, le curseur de la météo les
    /// baissait aussi).
    weather: bool,
    /// (v388) Une voix par des haut-parleurs (`pa::Source`) : à lancer sur la sortie.
    pa: Option<std::sync::Arc<Mutex<crate::pa::Shared>>>,
}

/// (v220) Un éclair tenu qui crépite : son numéro (une boucle par éclair), sa direction
/// vue de l'oreille (repère de l'écoute : x à droite, unitaire) et son volume (distance).
#[derive(Clone, Copy, Debug)]
pub struct CrackleAt {
    pub id: u64,
    pub dir: [f32; 3],
    pub gain: f32,
}

/// (v220) Volume propre du crépitement (× la distance, × le volume du jeu). (v236) « Augmente
/// le son du crépitement de l'éclair dans les mains de 50 % » : 0,33 (0,22 avant). (v247)
/// « Augmente le bruit du crépitement de l'éclair de 10 % » : 0,363.
const CRACKLE_VOLUME: f32 = 0.363;

/// (v215) Volume du jeu (Paramètres → Son), à part du volume de chaque son : changé, il
/// vaut tout de suite pour les sons en cours aussi (feu, bips de la bombe), comme le volume
/// des écrans pour leurs vidéos. Bits d'un `f32`.
static MASTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f19_999a);

fn master() -> f32 {
    if background_muted() {
        return 0.0;
    }
    f32::from_bits(MASTER.load(std::sync::atomic::Ordering::Relaxed))
}

/// (v355) La fenêtre du jeu n'est plus au premier plan.
static BACKGROUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// (v355) Paramètres → Son : les bruitages se taisent quand la fenêtre n'est plus au premier
/// plan (oui par défaut).
static MUTE_BACKGROUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// (v355) Les bruitages (pas le tchat vocal, qui ne passe pas par le volume du jeu, ni les
/// écrans, joués par le navigateur) sont-ils coupés parce que la fenêtre est en arrière-plan ?
fn background_muted() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    BACKGROUND.load(Relaxed) && MUTE_BACKGROUND.load(Relaxed)
}

/// (v355) La fenêtre du jeu passe au premier plan (`false`) ou n'y est plus (`true`) : les
/// sons en cours se taisent ou reprennent tout de suite. Sans effet s'il ne change pas.
pub fn set_background(on: bool) {
    let old = BACKGROUND.swap(on, std::sync::atomic::Ordering::Relaxed);
    if old != on && MUTE_BACKGROUND.load(std::sync::atomic::Ordering::Relaxed) {
        refresh_volumes();
    }
}

/// (v355) Le réglage « Couper les bruitages en arrière-plan ».
pub fn set_mute_background(on: bool) {
    let old = MUTE_BACKGROUND.swap(on, std::sync::atomic::Ordering::Relaxed);
    if old != on && BACKGROUND.load(std::sync::atomic::Ordering::Relaxed) {
        refresh_volumes();
    }
}

/// (v215) Volume du jeu (0 à 1) : les sons en cours le prennent tout de suite.
pub fn set_master(v: f32) {
    let v = v.clamp(0.0, 1.0);
    let old = MASTER.swap(v.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if old == v.to_bits() {
        return;
    }
    refresh_volumes();
}

/// (v234) Volume de la météo (Paramètres → Son : pluie et tonnerre), × celui du jeu. Bits
/// d'un `f32`, 1 par défaut.
static WEATHER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// (v234) Un menu est ouvert par-dessus la partie (Échap, paramètres…) : la pluie et le
/// tonnerre se taisent, et reprennent en revenant au jeu.
static WEATHER_HUSH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v234) Ce que la météo garde de son volume (curseur, menu ouvert).
fn weather_gain() -> f32 {
    if WEATHER_HUSH.load(std::sync::atomic::Ordering::Relaxed) {
        0.0
    } else {
        f32::from_bits(WEATHER.load(std::sync::atomic::Ordering::Relaxed))
    }
}

/// (v234) Volume de la météo (0 à 1) : la pluie et le tonnerre en cours le prennent tout
/// de suite.
pub fn set_weather_volume(v: f32) {
    let v = v.clamp(0.0, 1.0);
    let old = WEATHER.swap(v.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if old != v.to_bits() {
        refresh_volumes();
    }
}

/// (v234) « Coupe le son de la météo dans Échap » : `true` tant qu'un menu est ouvert
/// par-dessus la partie. Sans effet s'il ne change pas.
pub fn weather_hush(on: bool) {
    let old = WEATHER_HUSH.swap(on, std::sync::atomic::Ordering::Relaxed);
    if old != on {
        refresh_volumes();
    }
}

/// Redonne leur volume aux sons en cours (volume du jeu ou de la météo changé).
fn refresh_volumes() {
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            // (Commande vide : le fil du son redonne le volume à ses sons en cours.)
            let _ = tx.send(Cmd {
                file: "",
                volume: 0.0,
                delay: 0.0,
                speed: 1.0,
                voice: None,
                reopen: false,
                pcm: None,
                rain: None,
                crackle: None,
                weather: false,
                pa: None,
            });
        }
    }
}

/// Sortie son choisie (nom du périphérique ; vide : celle par défaut du système).
static OUTPUT: Mutex<String> = Mutex::new(String::new());

/// Sorties son du système (noms des périphériques), dans l'ordre où il les donne.
pub fn output_devices() -> Vec<String> {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    rodio::cpal::default_host()
        .output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// Choisit la sortie son (vide : celle par défaut du système) : les sons y partent dès
/// maintenant.
pub fn set_output(name: &str) {
    let changed = OUTPUT
        .lock()
        .map(|mut o| {
            let changed = *o != name;
            *o = name.to_string();
            changed
        })
        .unwrap_or(false);
    if !changed {
        return;
    }
    send_reopen();
}

/// Demande au fil du son de rouvrir la sortie (la choisie, sinon celle par défaut).
fn send_reopen() {
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Cmd {
                file: "",
                volume: 0.0,
                delay: 0.0,
                speed: 1.0,
                voice: None,
                reopen: true,
                pcm: None,
                rain: None,
                crackle: None,
                weather: false,
                pa: None,
            });
        }
    }
}

/// (v445) Pendant que le jeu reprend un casque Bluetooth (`casque`) : sa liaison est coupée
/// puis refaite. La surveillance de la sortie ne la rouvre pas ailleurs entre-temps (le son
/// du jeu sortirait des haut-parleurs pendant la coupure) ; une fois fini (`on` faux), elle
/// est rouverte, sur le casque revenu.
pub fn hold_output(on: bool) {
    HOLD.store(on, std::sync::atomic::Ordering::Relaxed);
    if !on {
        send_reopen();
    }
}

/// (v445) Voir `hold_output`.
static HOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v215) Windows ne baisse plus le son du jeu pendant une communication (voir
/// `minelib_platform::audio_no_ducking`) : « quand je ne suis pas dans le jeu, le son se
/// réduit lentement, et quand je reviens il réaugmente ».
fn no_ducking() {
    match minelib_platform::audio_no_ducking() {
        Ok(()) => log::info!("audio : son du jeu jamais baissé par Windows (communications)"),
        Err(e) => log::warn!("audio : baisse du son par Windows pas désactivée ({e})"),
    }
}

/// Ouvre la sortie choisie, sinon celle par défaut.
/// La sortie son choisie, ou celle par défaut. (v281) `say` : le dire dans le journal (pas à
/// chaque nouvel essai, toutes les trois secondes, quand il n'y a aucune sortie).
fn open_output(say: bool) -> Option<(OutputStream, rodio::OutputStreamHandle)> {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    let name = OUTPUT.lock().map(|o| o.clone()).unwrap_or_default();
    // (v281) Ouverte à la place de la sortie choisie (introuvable) : la surveillance la rouvre
    // dès qu'elle revient (`Watchdog`).
    FELL_BACK.store(!name.is_empty(), std::sync::atomic::Ordering::Relaxed);
    if !name.is_empty() {
        let dev = rodio::cpal::default_host()
            .output_devices()
            .ok()
            .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(name.as_str())));
        match dev.as_ref().map(OutputStream::try_from_device) {
            Some(Ok(out)) => {
                log::info!("audio : sortie « {name} »");
                FELL_BACK.store(false, std::sync::atomic::Ordering::Relaxed);
                note_format(dev.as_ref());
                return Some(out);
            }
            Some(Err(e)) if say => {
                log::warn!("audio : sortie « {name} » impossible à ouvrir ({e}), celle par défaut")
            }
            None if say => log::warn!("audio : sortie « {name} » introuvable, celle par défaut"),
            _ => {}
        }
    }
    match OutputStream::try_default() {
        Ok(out) => {
            note_format(rodio::cpal::default_host().default_output_device().as_ref());
            Some(out)
        }
        Err(_) => {
            if say {
                log::warn!("audio : aucune sortie son, jeu sans son");
            }
            None
        }
    }
}

/// (v281) La sortie choisie (Paramètres → Son) n'a pas pu être ouverte : celle par défaut l'a
/// remplacée.
static FELL_BACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v519) Cadence et canaux du mélangeur de la sortie ouverte : ceux que son périphérique
/// annonce (rodio les lui donne, `OutputStream::try_from_device`). Les files de sons lui
/// arrivent déjà converties (`Uniform`) ; s'il en a d'autres (rodio a dû se rabattre sur un
/// autre format), il convertit encore une fois, d'un seul tenant.
static OUT_RATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(48_000);
static OUT_CHANNELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2);

fn note_format(dev: Option<&rodio::cpal::Device>) {
    use rodio::cpal::traits::DeviceTrait;
    if let Some(c) = dev.and_then(|d| d.default_output_config().ok()) {
        OUT_RATE.store(
            c.sample_rate().0.max(1),
            std::sync::atomic::Ordering::Relaxed,
        );
        OUT_CHANNELS.store(
            u32::from(c.channels().max(1)),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

/// (v519) Une file de sons sur la sortie `handle`, passée à la cadence de la sortie par
/// `Uniform` (et non par rodio). `fill` y met ses premiers sons (et son volume) avant qu'elle
/// ne parte.
fn new_sink(handle: &rodio::OutputStreamHandle, fill: impl FnOnce(&Sink)) -> Option<Sink> {
    let (sink, queue) = Sink::new_idle();
    fill(&sink);
    let rate = OUT_RATE.load(std::sync::atomic::Ordering::Relaxed);
    let channels = OUT_CHANNELS.load(std::sync::atomic::Ordering::Relaxed) as u16;
    handle.play_raw(Uniform::new(queue, rate, channels)).ok()?;
    Some(sink)
}

/// Canaux au plus d'une sortie (7.1 : 8).
const MAX_CH: usize = 8;

/// (v519) Une source (une file de sons) passée à la cadence et aux canaux de la sortie.
///
/// « Des fois haumax m'entendait avec une voix aiguë dans mon micro, comme si le son pouvait
/// être accéléré ou ralenti » (Viendax, 13 décembre 2026). rodio 0.19 convertit chaque file
/// (`UniformSourceIterator`) morceau par morceau : au bout d'un morceau, il relit la cadence
/// de la file avant qu'elle ne passe au son suivant, donc celle du son qui vient de finir.
/// Entre deux paquets de voix (le réseau n'est jamais régulier), la file d'une voix se vide et
/// rodio y glisse un silence à 44,1 kHz ; les 512 échantillons suivants, ceux du paquet d'après
/// (à 16 kHz), étaient lus comme s'ils étaient à 44,1 kHz : 2,76 fois trop vite, 17 demi-tons
/// trop haut. La voix, jouée plus vite qu'elle n'arrive, revidait la file aussitôt. Et le début
/// de chaque son d'une file neuve était lu à 48 kHz en mono (ce que se dit une file vide) : les
/// haut-parleurs d'un micro, tous les bruitages.
///
/// Ici, chaque morceau commence par son premier échantillon : la file passe alors au son qui le
/// donne, et ce n'est qu'ensuite que sa cadence, ses canaux et sa longueur sont lus. Le calcul
/// est celui de rodio (interpolation linéaire entre deux images, un son mono sur les deux
/// premiers canaux, les canaux en trop laissés), sans rien perdre d'un morceau à l'autre.
pub(crate) struct Uniform<I> {
    input: I,
    /// La sortie : cadence, canaux.
    rate: u32,
    channels: usize,
    /// Le morceau en cours : cadence, canaux, échantillons qui en restent après ceux déjà lus
    /// (`None` : jusqu'à la fin de la source ; 0 : le suivant est un nouveau morceau).
    from_rate: u32,
    from_ch: usize,
    left: Option<usize>,
    /// Les deux images de la source (aux canaux de la sortie) entre lesquelles on est, et où :
    /// `t` va de 0 (sur `a`) à 1 (sur `b`).
    a: [f32; MAX_CH],
    b: [f32; MAX_CH],
    t: f64,
    /// L'image en cours de sortie, et son canal suivant (`channels` : la suivante à calculer).
    out: [f32; MAX_CH],
    at: usize,
    /// Les deux premières images lues ; la source finie.
    started: bool,
    done: bool,
}

impl<I: Source<Item = f32>> Uniform<I> {
    pub(crate) fn new(input: I, rate: u32, channels: u16) -> Self {
        let channels = usize::from(channels).clamp(1, MAX_CH);
        Self {
            input,
            rate: rate.max(1),
            channels,
            from_rate: 1,
            from_ch: 1,
            left: Some(0),
            a: [0.0; MAX_CH],
            b: [0.0; MAX_CH],
            t: 0.0,
            out: [0.0; MAX_CH],
            at: channels,
            started: false,
            done: false,
        }
    }

    /// L'image suivante de la source, aux canaux de la sortie (`None` : la source est finie).
    fn frame(&mut self) -> Option<[f32; MAX_CH]> {
        let first = self.input.next()?;
        if self.left == Some(0) {
            // Un nouveau morceau. Son premier échantillon est lu : une file est passée au son
            // qui le donne, ce qu'elle dit maintenant vaut pour lui (et sa longueur compte ce
            // qui reste après lui).
            self.from_rate = self.input.sample_rate().max(1);
            self.from_ch = usize::from(self.input.channels()).max(1);
            self.left = self.input.current_frame_len();
        } else if let Some(left) = &mut self.left {
            *left -= 1;
        }
        let mut raw = [0.0f32; MAX_CH];
        raw[0] = first;
        for c in 1..self.from_ch {
            let s = self.input.next()?;
            if let Some(slot) = raw.get_mut(c) {
                *slot = s;
            }
            if let Some(left) = &mut self.left {
                *left = left.saturating_sub(1);
            }
        }
        // Les canaux de la sortie, comme rodio : chacun le sien ; un son mono aussi sur le
        // deuxième ; rien sur ceux que la source n'a pas.
        let mut f = [0.0f32; MAX_CH];
        for (c, v) in f.iter_mut().enumerate().take(self.channels) {
            *v = if c < self.from_ch {
                raw[c]
            } else if c == 1 && self.from_ch == 1 {
                raw[0]
            } else {
                0.0
            };
        }
        Some(f)
    }
}

impl<I: Source<Item = f32>> Iterator for Uniform<I> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.at >= self.channels {
            if self.done {
                return None;
            }
            if !self.started {
                self.a = self.frame()?;
                self.b = self.frame().unwrap_or(self.a);
                self.t = 0.0;
                self.started = true;
            } else {
                self.t += f64::from(self.from_rate) / f64::from(self.rate);
                while self.t >= 1.0 {
                    self.t -= 1.0;
                    self.a = self.b;
                    let Some(f) = self.frame() else {
                        self.done = true;
                        return None;
                    };
                    self.b = f;
                }
            }
            let t = self.t as f32;
            for c in 0..self.channels {
                self.out[c] = self.a[c] + (self.b[c] - self.a[c]) * t;
            }
            self.at = 0;
        }
        let v = self.out[self.at];
        self.at += 1;
        Some(v)
    }
}

impl<I: Source<Item = f32>> Source for Uniform<I> {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels as u16
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// (v519) Paquets en attente dans la file d'une voix au-delà desquels on repart au présent
/// (le retard accumulé est jeté).
const VOICE_BACKLOG: usize = 8;
/// (v519) Silence posé devant un paquet de voix qui arrive dans une file vide (le premier,
/// ou après un paquet en retard) : un paquet léger (40 ms), de quoi attendre le suivant sans
/// trou si le réseau le retarde un peu.
const VOICE_CUSHION: usize = minelib_net::voice::LIGHT;

/// (v519) Un paquet de voix (16 kHz) au bout de la file de son joueur.
fn voice_append(sink: &Sink, samples: Vec<i16>) {
    // Trop de retard accumulé : on repart au présent.
    if sink.len() > VOICE_BACKLOG {
        sink.clear();
        sink.play();
    }
    if sink.empty() {
        sink.append(rodio::buffer::SamplesBuffer::new(
            1,
            minelib_net::voice::RATE,
            vec![0i16; VOICE_CUSHION],
        ));
    }
    sink.append(rodio::buffer::SamplesBuffer::new(
        1,
        minelib_net::voice::RATE,
        samples,
    ));
}

/// (v281) « Des fois je suis obligé de changer le périphérique de son puis le remettre pour
/// entendre ; corrige, je ne dois pas avoir besoin de le faire. » La sortie ouverte par rodio
/// (cpal) reste celle du lancement : quand Windows change de sortie par défaut (casque branché,
/// Bluetooth revenu), le son continue là-bas ; quand le périphérique se perd (débranché, mis en
/// veille, pris par une autre application), le flux s'arrête sans rien dire (rodio écrit
/// l'erreur sur la sortie d'erreur, rien d'autre) et le jeu devient muet. Choisir une autre
/// sortie puis la remettre la rouvrait. Le fil du son le fait maintenant tout seul : chaque
/// seconde, il regarde si la sortie par défaut du système a changé (quand on la suit), et si un
/// son muet sans fin (`probe`) avance encore ; sinon, il rouvre la sortie. Sans aucune sortie,
/// il réessaie toutes les trois secondes ; la sortie choisie introuvable (casque éteint), il la
/// reprend dès qu'elle revient.
struct Watchdog {
    /// Son muet sans fin sur la sortie : sa position avance tant qu'elle joue.
    probe: Option<Sink>,
    last_pos: Duration,
    /// Depuis quand sa position n'avance plus.
    stalled_since: Option<std::time::Instant>,
    /// La sortie par défaut du système à l'ouverture, quand c'est elle qu'on suit.
    default_name: Option<String>,
    /// Pas de sortie du tout : on réessaie.
    none: bool,
    /// La sortie choisie, remplacée par celle par défaut : on la reprend quand elle revient.
    missing: Option<String>,
    /// Vérifications faites (une par seconde).
    ticks: u32,
    next_check: std::time::Instant,
}

impl Watchdog {
    fn new(handle: Option<&rodio::OutputStreamHandle>, host: &rodio::cpal::Host) -> Self {
        use rodio::cpal::traits::{DeviceTrait, HostTrait};
        let probe = handle
            .and_then(|h| new_sink(h, |s| s.append(rodio::source::Zero::<f32>::new(1, 48_000))));
        let follows_default = OUTPUT.lock().map(|o| o.is_empty()).unwrap_or(true);
        let default_name = follows_default
            .then(|| host.default_output_device().and_then(|d| d.name().ok()))
            .flatten();
        let missing = FELL_BACK
            .load(std::sync::atomic::Ordering::Relaxed)
            .then(|| OUTPUT.lock().map(|o| o.clone()).unwrap_or_default())
            .filter(|n| !n.is_empty());
        let now = std::time::Instant::now();
        Self {
            probe,
            last_pos: Duration::ZERO,
            stalled_since: None,
            default_name,
            none: handle.is_none(),
            missing,
            ticks: 0,
            next_check: now + Duration::from_secs(if handle.is_none() { 3 } else { 1 }),
        }
    }

    /// Pourquoi rouvrir la sortie maintenant (au plus une fois par seconde), s'il le faut.
    fn lost(&mut self, host: &rodio::cpal::Host) -> Option<String> {
        use rodio::cpal::traits::{DeviceTrait, HostTrait};
        let now = std::time::Instant::now();
        if now < self.next_check {
            return None;
        }
        self.next_check = now + Duration::from_secs(1);
        // (v445) Casque Bluetooth en cours de reprise : on attend qu'il revienne.
        if HOLD.load(std::sync::atomic::Ordering::Relaxed) {
            self.stalled_since = None;
            return None;
        }
        if self.none {
            return Some("aucune sortie son jusqu'ici, nouvel essai".to_string());
        }
        // La sortie choisie est revenue (toutes les trois secondes : lister les périphériques
        // coûte un peu plus).
        self.ticks = self.ticks.wrapping_add(1);
        if let Some(name) = &self.missing {
            if self.ticks.is_multiple_of(3) {
                let back = host.output_devices().ok().is_some_and(|mut it| {
                    it.any(|d| d.name().ok().as_deref() == Some(name.as_str()))
                });
                if back {
                    return Some(format!("sortie « {name} » revenue"));
                }
            }
        }
        if let Some(opened) = &self.default_name {
            let current = host.default_output_device().and_then(|d| d.name().ok());
            if let Some(cur) = current.filter(|c| c != opened) {
                return Some(format!("sortie par défaut changée (« {opened} » → « {cur} »)"));
            }
        }
        if let Some(p) = &self.probe {
            let pos = p.get_pos();
            if pos != self.last_pos {
                self.last_pos = pos;
                self.stalled_since = None;
            } else if now - *self.stalled_since.get_or_insert(now) >= Duration::from_secs(2) {
                return Some("la sortie ne joue plus (périphérique perdu ou en veille)".to_string());
            }
        }
        None
    }
}

/// (v216) La boucle de la pluie sur la sortie `handle`. (v219) Sa hauteur ondule lentement : la
/// boucle de 7 s ne se reconnaît plus.
fn rain_sink(handle: &rodio::OutputStreamHandle) -> Option<Sink> {
    new_sink(handle, |s| {
        let (pcm, rate) = synth::rain_loop();
        s.append(Wobble::new(pcm, rate, jitter()));
    })
}

fn sender() -> Option<&'static Mutex<Sender<Cmd>>> {
    static TX: OnceLock<Option<Mutex<Sender<Cmd>>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = channel::<Cmd>();
        let spawned = std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                let host = rodio::cpal::default_host();
                let mut out = open_output(true);
                no_ducking();
                // (v281) La sortie est surveillée : rouverte toute seule (voir `Watchdog`).
                let mut watch = Watchdog::new(out.as_ref().map(|o| &o.1), &host);
                let mut cache: HashMap<
                    &'static str,
                    rodio::source::Buffered<Decoder<Cursor<&'static [u8]>>>,
                > = HashMap::new();
                // Chaque son avec son volume propre (sans le volume du jeu, `master`).
                let mut sinks: Vec<(Sink, f32)> = Vec::new();
                // Une file par joueur qui parle.
                let mut voices: HashMap<u64, Sink> = HashMap::new();
                // (v216) La pluie : une boucle, créée à la première averse, et son volume
                // propre (sans celui du jeu).
                let mut rain: Option<(Sink, f32)> = None;
                // (v281) Son dernier volume demandé (> 0 : elle tombe), pour la reprendre sur
                // une sortie rouverte.
                let mut rain_volume = 0.0f32;
                // (v217) Les tonnerres en cours, à part : ils se taisent quand on quitte la
                // partie.
                let mut thunders: Vec<(Sink, f32)> = Vec::new();
                // (v220) Crépitements des éclairs tenus : une boucle par éclair.
                let mut crackling: HashMap<u64, rodio::SpatialSink> = HashMap::new();
                // (v388) Les voix par des haut-parleurs (`pa::Source`) : à leur volume, déjà dans
                // leurs échantillons (comme la voix directe, celui choisi pour ce joueur).
                let mut pa: Vec<Sink> = Vec::new();
                // (v281) Essais de suite sans aucune sortie son.
                let mut silent_tries = 0u32;
                loop {
                    // (v281) Réveillé au moins deux fois par seconde : la surveillance de la
                    // sortie tourne même quand aucun son ne part.
                    let cmd = match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(cmd) => Some(cmd),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    let lost = watch.lost(&host);
                    if lost.is_some() || cmd.as_ref().is_some_and(|c| c.reopen) {
                        // (Sans aucune sortie, l'essai revient toutes les trois secondes : dit
                        // la première fois, puis toutes les cinq minutes.)
                        if watch.none {
                            silent_tries += 1;
                        } else {
                            silent_tries = 0;
                        }
                        let say = silent_tries == 0 || silent_tries % 100 == 1;
                        if let Some(why) = lost.as_ref().filter(|_| say) {
                            log::warn!("audio : {why} : sortie rouverte");
                        }
                        // Les sons en cours étaient liés à l'ancienne sortie.
                        sinks.clear();
                        thunders.clear();
                        voices.clear();
                        rain = None;
                        crackling.clear();
                        pa.clear();
                        crate::pa::forget_all();
                        watch.probe = None;
                        // (L'ancienne fermée d'abord : un périphérique peut ne s'ouvrir
                        // qu'une fois.)
                        drop(out.take());
                        out = open_output(say);
                        if out.is_some() {
                            no_ducking();
                        }
                        watch = Watchdog::new(out.as_ref().map(|o| &o.1), &host);
                        // La pluie en cours reprend (le jeu ne redit son volume que quand il
                        // change).
                        if let Some((_, h)) = out.as_ref().filter(|_| rain_volume > 0.0) {
                            rain = rain_sink(h).map(|s| {
                                s.set_volume(rain_volume * master() * weather_gain());
                                (s, rain_volume)
                            });
                        }
                    }
                    let Some(cmd) = cmd.filter(|c| !c.reopen) else {
                        continue;
                    };
                    let Some((_, handle)) = &out else {
                        continue;
                    };
                    sinks.retain(|s| !s.0.empty());
                    // (v220) Crépitements : une boucle par éclair tenu, qui suit sa direction
                    // (l'oreille la plus proche l'entend plus fort) et sa distance (volume).
                    // Les oreilles à un bloc l'une de l'autre, l'éclair à un bloc : rodio ne
                    // baisse pas le son de lui-même (la distance est dans `gain`).
                    if let Some(list) = cmd.crackle {
                        crackling.retain(|id, sink| {
                            let keep = list.iter().any(|c| c.id == *id);
                            if !keep {
                                sink.stop();
                            }
                            keep
                        });
                        let (left, right) = ([-0.5, 0.0, 0.0], [0.5, 0.0, 0.0]);
                        for c in list {
                            let sink = match crackling.entry(c.id) {
                                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                                std::collections::hash_map::Entry::Vacant(e) => {
                                    match rodio::SpatialSink::try_new(handle, c.dir, left, right) {
                                        Ok(s) => {
                                            s.append(Crackle::new(
                                                c.id ^ (jitter().to_bits() as u64) << 20,
                                            ));
                                            e.insert(s)
                                        }
                                        Err(_) => continue,
                                    }
                                }
                            };
                            sink.set_emitter_position(c.dir);
                            sink.set_volume(CRACKLE_VOLUME * c.gain * master());
                        }
                        continue;
                    }
                    // (v216) Pluie : son de fond en boucle, à son volume (× celui du jeu).
                    if let Some(volume) = cmd.rain {
                        // (v217) Partie quittée : le tonnerre en cours se tait aussi.
                        if volume < 0.0 {
                            thunders.clear();
                        }
                        if volume <= 0.0 {
                            rain_volume = 0.0;
                            if let Some((r, base)) = &mut rain {
                                r.pause();
                                *base = 0.0;
                            }
                            continue;
                        }
                        rain_volume = volume;
                        if rain.is_none() {
                            rain = rain_sink(handle).map(|s| (s, volume));
                        }
                        if let Some((r, base)) = &mut rain {
                            *base = volume;
                            r.set_volume(volume * master() * weather_gain());
                            r.play();
                        }
                        continue;
                    }
                    // (v216) Son calculé (tonnerre). (v281) Celui de la météo seulement suit
                    // son volume ; les autres, celui du jeu, comme les sons enregistrés.
                    if let Some((samples, rate)) = cmd.pcm {
                        let weather = cmd.weather;
                        let list = if weather { &mut thunders } else { &mut sinks };
                        list.retain(|s| !s.0.empty());
                        if list.len() >= if weather { 16 } else { 48 } {
                            list.remove(0);
                        }
                        let gain = if weather { weather_gain() } else { 1.0 };
                        if let Some(sink) = new_sink(handle, |sink| {
                            sink.set_volume(cmd.volume * master() * gain);
                            sink.append(
                                rodio::buffer::SamplesBuffer::new(1, rate, samples)
                                    .speed(cmd.speed.clamp(0.5, 2.0))
                                    .delay(Duration::from_secs_f32(cmd.delay.max(0.0))),
                            );
                        }) {
                            list.push((sink, cmd.volume));
                        }
                        continue;
                    }
                    // (v215) Volume du jeu changé : tout de suite pour les sons en cours.
                    // (v234) Pareil pour celui de la météo (curseur, menu ouvert).
                    // (v388) Une voix par des haut-parleurs : sa source.
                    if let Some(shared) = cmd.pa {
                        pa.retain(|s| !s.empty());
                        if let Some(sink) =
                            new_sink(handle, |sink| sink.append(crate::pa::Source::new(shared)))
                        {
                            pa.push(sink);
                        }
                        continue;
                    }
                    if cmd.file.is_empty() && cmd.voice.is_none() {
                        let m = master();
                        for (sink, base) in &sinks {
                            sink.set_volume(base * m);
                        }
                        let w = m * weather_gain();
                        for (sink, base) in &thunders {
                            sink.set_volume(base * w);
                        }
                        if let Some((r, base)) = &rain {
                            r.set_volume(base * w);
                        }
                        continue;
                    }
                    if let Some((who, samples)) = cmd.voice {
                        let Some(sink) = (match voices.entry(who) {
                            std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                            std::collections::hash_map::Entry::Vacant(e) => {
                                new_sink(handle, |_| {}).map(|s| e.insert(s))
                            }
                        }) else {
                            continue;
                        };
                        sink.set_volume(cmd.volume);
                        voice_append(sink, samples);
                        continue;
                    }
                    let Some(src) = cache.get(cmd.file).cloned().or_else(|| {
                        let bytes = FILES.iter().find(|f| f.0 == cmd.file)?.1;
                        let dec = Decoder::new(Cursor::new(bytes)).ok()?.buffered();
                        cache.insert(cmd.file, dec.clone());
                        Some(dec)
                    }) else {
                        continue;
                    };
                    // Au plus 48 sons à la fois (rafales) : les plus anciens finissent.
                    if sinks.len() >= 48 {
                        sinks.remove(0);
                    }
                    if let Some(sink) = new_sink(handle, |sink| {
                        sink.set_volume(cmd.volume * master());
                        sink.append(
                            src.speed(cmd.speed.clamp(0.5, 2.0))
                                .delay(Duration::from_secs_f32(cmd.delay.max(0.0))),
                        );
                    }) {
                        sinks.push((sink, cmd.volume));
                    }
                }
            });
        spawned.ok().map(|_| Mutex::new(tx))
    })
    .as_ref()
}

thread_local! {
    /// (v355) Sons coupés le temps de traiter des évènements en retard (voir `muted_scope`).
    static MUET: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// (v355) Tant que la garde rendue vit (et si `on`), les sons joués sur ce fil ne partent
/// pas : des évènements du réseau qui ont attendu (le jeu figé) sont traités sans leurs bruits,
/// qui partiraient tous en retard d'un coup.
pub fn muted_scope(on: bool) -> Muted {
    if on {
        MUET.with(|m| m.set(m.get() + 1));
    }
    Muted(on)
}

/// (v355) Voir [`muted_scope`].
pub struct Muted(bool);

impl Drop for Muted {
    fn drop(&mut self) {
        if self.0 {
            MUET.with(|m| m.set(m.get().saturating_sub(1)));
        }
    }
}

fn muet() -> bool {
    MUET.with(|m| m.get() > 0)
}

/// Joue `sfx` après `delay` secondes, à `gain` (distance… 0..1), au volume du jeu
/// (`set_master`).
pub fn play(sfx: Sfx, delay: f32, gain: f32) {
    if gain <= 0.0 || master() <= 0.0 || muet() {
        return;
    }
    let (file, volume) = file_of(sfx);
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Cmd {
                file,
                volume: volume * gain,
                delay,
                speed: pitch_of(sfx),
                voice: None,
                reopen: false,
                pcm: None,
                rain: None,
                crackle: None,
                weather: false,
                pa: None,
            });
        }
    }
}

/// (v217) Numéro de la partie pour les sons de la météo : un tonnerre encore en calcul
/// quand on la quitte ne part plus.
static WEATHER_EPOCH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// (v217) La partie est quittée : la pluie s'arrête et les tonnerres en cours se taisent
/// (ils continuaient à l'accueil).
pub fn weather_off() {
    WEATHER_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    send_rain(-1.0);
}

/// (v216) Volume du bruit de la pluie (0 : elle s'arrête), sans le volume du jeu (il s'y
/// ajoute, voir `set_master`). À appeler quand il change : la pluie continue toute seule
/// entre deux appels.
pub fn rain(volume: f32) {
    send_rain(volume.clamp(0.0, 1.0));
}

fn send_rain(volume: f32) {
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Cmd {
                file: "",
                volume: 0.0,
                delay: 0.0,
                speed: 1.0,
                voice: None,
                reopen: false,
                pcm: None,
                rain: Some(volume),
                crackle: None,
                weather: false,
                pa: None,
            });
        }
    }
}

/// (v216) Tonnerre d'un éclair tombé à `distance` blocs : calculé pour cette distance
/// (un claquement sec tout près, un roulement sourd au loin ; voir `synth::thunder`), il
/// arrive après le temps que met le son à venir (343 blocs par seconde, comme en vrai).
/// Le calcul se fait dans un fil à part : le jeu n'attend pas.
pub fn thunder(distance: f32, seed: u32, gain: f32) {
    // (v234) Météo à zéro ou menu ouvert : pas de tonnerre à calculer.
    if master() <= 0.0 || weather_gain() <= 0.0 {
        return;
    }
    let Some(tx) = sender().and_then(|tx| tx.lock().ok().map(|t| t.clone())) else {
        return;
    };
    let started = std::time::Instant::now();
    let epoch = WEATHER_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
    let _ = std::thread::Builder::new()
        .name("tonnerre".into())
        .spawn(move || {
            let (pcm, rate) = synth::thunder(distance, seed);
            // (v217) Partie quittée entre-temps : il ne part plus.
            if WEATHER_EPOCH.load(std::sync::atomic::Ordering::Relaxed) != epoch {
                return;
            }
            let delay = distance / 343.0 - started.elapsed().as_secs_f32();
            let _ = tx.send(Cmd {
                file: "",
                volume: synth::thunder_gain(distance) * gain,
                delay: delay.max(0.0),
                // (v219) Chaque coup de tonnerre un peu plus aigu ou plus grave (déjà
                // différent par son tirage).
                speed: 2f32.powf(THUNDER_SPREAD * jitter() / 12.0),
                voice: None,
                reopen: false,
                pcm: Some((pcm, rate)),
                rain: None,
                crackle: None,
                weather: true,
                pa: None,
            });
        });
}

/// Joue un paquet de voix d'un joueur (`volume` : réglage du joueur × distance).
/// (v388) Un paquet de la voix de `who`, pour les haut-parleurs qui la diffusent (voir `pa`).
pub fn pa_feed(who: u64, pcm: &[i16]) {
    crate::pa::feed(who, pcm);
}

/// (v388) La voix de `who` passe par ces haut-parleurs, entendus d'ici (`taps`), à ce volume
/// (`master` : celui de sa voix directe, sans la distance) ; sa source est lancée au besoin.
pub fn pa_set(who: u64, taps: Vec<crate::pa::Tap>, master: f32) {
    crate::pa::set(who, taps, master, |shared| {
        if let Some(tx) = sender() {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(Cmd {
                    file: "",
                    volume: 0.0,
                    delay: 0.0,
                    speed: 1.0,
                    voice: None,
                    reopen: false,
                    pcm: None,
                    rain: None,
                    crackle: None,
                    weather: false,
                    pa: Some(shared),
                });
            }
        }
    });
}

pub fn voice(who: u64, samples: Vec<i16>, volume: f32) {
    if let Some(tx) = sender() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(Cmd {
                file: "",
                volume,
                delay: 0.0,
                speed: 1.0,
                voice: Some((who, samples)),
                reopen: false,
                pcm: None,
                rain: None,
                crackle: None,
                weather: false,
                pa: None,
            });
        }
    }
}

/// (v216) Sons calculés : la pluie et le tonnerre. Pas d'enregistrement : le tonnerre est
/// refait pour chaque éclair selon sa distance, et la pluie est une boucle sans raccord.
pub mod synth {
    use std::f32::consts::TAU;

    /// Cadence des sons calculés (Hz).
    pub const RATE: u32 = 32_000;

    struct Noise(u32);

    impl Noise {
        /// Bruit blanc, −1 … 1.
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 8) as f32 / 8_388_608.0 - 1.0
        }

        /// 0 … 1.
        fn unit(&mut self) -> f32 {
            self.next() * 0.5 + 0.5
        }
    }

    /// Filtre passe-bas à un pôle : coefficient pour la fréquence de coupure `hz`.
    fn pole(hz: f32) -> f32 {
        1.0 - (-TAU * hz / RATE as f32).exp()
    }

    /// Ce que deux de ces filtres à la suite laissent d'un bruit blanc (rapport des
    /// niveaux) : de quoi rendre à un bruit filtré le niveau demandé.
    fn kept(a: f32) -> f32 {
        let r = 1.0 - a;
        let r2 = r * r;
        a * a * ((1.0 + r2) / (1.0 - r2).powi(3)).sqrt()
    }

    /// Une bouffée de bruit filtré (sous `hz`) à partir de l'instant `at` : montée en
    /// `attack` s, éteinte en `decay` s, de niveau `gain`.
    fn burst(
        out: &mut [f32],
        rng: &mut Noise,
        at: f32,
        gain: f32,
        attack: f32,
        decay: f32,
        hz: f32,
    ) {
        let start = (at * RATE as f32) as usize;
        let len = ((attack + decay * 7.0) * RATE as f32) as usize;
        let a = pole(hz.clamp(40.0, 12_000.0));
        let k = gain / kept(a);
        let (mut y1, mut y2) = (0.0f32, 0.0f32);
        for i in 0..len {
            let Some(o) = out.get_mut(start + i) else {
                break;
            };
            let t = i as f32 / RATE as f32;
            let env = if t < attack {
                t / attack
            } else {
                (-(t - attack) / decay).exp()
            };
            y1 += a * (rng.next() - y1);
            y2 += a * (y1 - y2);
            *o += y2 * env * k;
        }
    }

    /// (v219) « Pop » d'un objet ramassé (90 ms) : une note qui monte vite (de 520 à
    /// 1 250 Hz), avec un peu de son harmonique et un claquement de bruit au tout début,
    /// éteinte en douceur.
    pub fn pop() -> (Vec<i16>, u32) {
        let n = (RATE as f32 * 0.09) as usize;
        let mut rng = Noise(0x51a7_c0de);
        let mut phase = 0.0f32;
        let mut s: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let k = (t / 0.09).min(1.0);
                let f = 520.0 * (1250.0f32 / 520.0).powf(k.sqrt());
                phase += TAU * f / RATE as f32;
                let attack = (t / 0.003).min(1.0);
                let env = attack * (-t / 0.028).exp();
                let click = if t < 0.0015 {
                    rng.next() * (1.0 - t / 0.0015)
                } else {
                    0.0
                };
                (phase.sin() + 0.25 * (2.0 * phase).sin()) * env + 0.3 * click
            })
            .collect();
        let fade = (RATE as usize / 200).min(n);
        for (i, v) in s[n - fade..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / fade as f32;
        }
        let peak = s.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        let k = 0.9 * 32767.0 / peak;
        (s.iter().map(|v| (v * k) as i16).collect(), RATE)
    }

    /// (v247) Filtre passe-bande à état (Chamberlin) : un pas, pour la fréquence `hz` et
    /// l'amortissement `q` (0,1 : étroit … 1,4 : large). Rend la bande.
    fn svf(st: &mut (f32, f32), x: f32, hz: f32, q: f32) -> f32 {
        let f = 2.0 * (std::f32::consts::PI * hz.min(RATE as f32 / 6.0) / RATE as f32).sin();
        let (low, band) = st;
        *low += f * *band;
        let high = x - *low - q * *band;
        *band += f * high;
        *band
    }

    /// (v247) Normalise et convertit un son court (crête à 90 %, fondu des 5 dernières ms).
    fn finish_short(mut s: Vec<f32>) -> (Vec<i16>, u32) {
        let n = s.len();
        let fade = (RATE as usize / 200).min(n);
        for (i, v) in s[n - fade..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / fade as f32;
        }
        let peak = s.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        let k = 0.9 * 32767.0 / peak;
        (s.iter().map(|v| (v * k) as i16).collect(), RATE)
    }

    /// (v266) Arc court de la Foudre de Zeus (8 blocs) : « un son d'éclair, mais pas celui
    /// qu'on a déjà : un petit coup sec ». Le claquement d'un éclair tout proche, sans son
    /// roulement : un coup de fouet (bruit large, très bref), deux ou trois éclats plus
    /// petits dans les 50 ms qui suivent (l'air qui se déchire), un coup sourd qui lui donne
    /// du corps et une courte queue de souffle. Un cinquième de seconde ; tirés de `seed` :
    /// hauteur, place et force des éclats. Jamais deux fois le même. (v247 : une décharge
    /// qui bourdonnait et grésillait un tiers de seconde.) (v281) Le coup qui touche quelqu'un
    /// (`zeus_hit`) ; le petit éclair a sa décharge (`arc_blast`).
    pub fn crack(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(2_246_822_519) | 1);
        let secs = 0.17 + 0.05 * rng.unit();
        let tone = 2400.0 + 1600.0 * rng.unit();
        let thump = 85.0 + 30.0 * rng.unit();
        // Éclats secondaires : (instant, force).
        let mut bursts = [(0.0f32, 0.0f32); 3];
        let count = 2 + (rng.unit() * 1.99) as usize;
        for b in bursts.iter_mut().take(count) {
            *b = (0.008 + 0.047 * rng.unit(), 0.35 + 0.4 * rng.unit());
        }
        let n = (secs * RATE as f32) as usize;
        let (mut bright, mut air) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
        let mut phase = 0.0f32;
        let s = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let noise = rng.next();
                // Le coup : plein bruit pendant 1,5 ms, puis il s'éteint en une dizaine de ms.
                let hit = (t / 0.0004).min(1.0) * (-t / 0.009).exp();
                let mut env = 1.7 * hit;
                for &(at, force) in &bursts {
                    if t >= at {
                        env += force * (-(t - at) / 0.004).exp();
                    }
                }
                let snap = noise * env * 0.55 + svf(&mut bright, noise, tone, 0.7) * env;
                // Le corps : un coup sourd qui glisse vers le grave.
                phase = (phase + thump * (1.0 - 0.35 * (t / secs)) / RATE as f32).fract();
                let body = (std::f32::consts::TAU * phase).sin() * (-t / 0.028).exp() * 0.75;
                // La queue : un souffle grave, très court.
                let tail = svf(&mut air, noise, 520.0, 1.2) * (-t / 0.05).exp() * 0.45;
                snap + body + tail
            })
            .collect();
        finish_short(s)
    }

    /// (v281) Petit éclair de la Foudre de Zeus (8 blocs, sans charge) : « change le son par un
    /// truc plus impressionnant ». Une décharge qu'on sent : un claquement sec et clair (l'air
    /// qui se déchire, deux ou trois répliques), un coup de fouet électrique qui siffle en
    /// plongeant, l'arc qui rugit (un train d'étincelles serrées, rauque, dont la hauteur
    /// tremble et qui vacille par à-coups, sur un bourdonnement grave), des étincelles qui
    /// crépitent de moins en moins, un coup sourd qui descend dans le grave, et un court
    /// roulement de tonnerre avec ses échos. Un peu plus d'une seconde ; tirés de `seed` :
    /// hauteurs, durée de l'arc, à-coups, étincelles, échos. Jamais deux fois le même.
    pub fn arc_blast(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(2_480_367_069) | 1);
        let secs = 1.1 + 0.3 * rng.unit();
        let n = (secs * RATE as f32) as usize;
        let mut out = vec![0.0f32; n];
        // Le roulement : le souffle grave du coup, puis deux à quatre échos de plus en plus
        // tardifs, faibles et sourds.
        burst(&mut out, &mut rng, 0.0, 0.6, 0.003, 0.09, 1100.0);
        let echoes = 2 + (rng.unit() * 2.99) as usize;
        for k in 0..echoes {
            let at = 0.06 + 0.12 * k as f32 + 0.08 * rng.unit();
            let gain = (0.6 - 0.1 * k as f32) * (0.75 + 0.25 * rng.unit());
            let decay = 0.12 + 0.1 * rng.unit() + 0.05 * k as f32;
            let (attack, hz) = (0.015 + 0.02 * rng.unit(), 150.0 + 170.0 * rng.unit());
            burst(&mut out, &mut rng, at, gain, attack, decay, hz);
        }
        let tone = 2800.0 + 1800.0 * rng.unit();
        // Répliques du claquement : (instant, force).
        let mut cracks = [(0.0f32, 0.0f32); 3];
        let count = 2 + (rng.unit() * 1.99) as usize;
        for c in cracks.iter_mut().take(count) {
            *c = (0.006 + 0.045 * rng.unit(), 0.35 + 0.45 * rng.unit());
        }
        let (whip_from, whip_to) = (4500.0 + 2500.0 * rng.unit(), 380.0 + 300.0 * rng.unit());
        let whip_len = 0.06 + 0.05 * rng.unit();
        // L'arc : sa hauteur (étincelles par seconde), sa durée, ses à-coups par seconde.
        let rip_hz = 105.0 + 70.0 * rng.unit();
        let arc_len = 0.3 + 0.22 * rng.unit();
        let flicker = 14.0 + 16.0 * rng.unit();
        let rip_band = 1500.0 + 1300.0 * rng.unit();
        let sparks = 70.0 + 70.0 * rng.unit();
        let boom = 62.0 + 26.0 * rng.unit();
        let (mut bright, mut band, mut hum, mut fizz) =
            ((0.0f32, 0.0f32), (0.0f32, 0.0f32), (0.0f32, 0.0f32), (0.0f32, 0.0f32));
        let (mut p_whip, mut p_rip, mut p_boom) = (0.0f32, 0.0f32, 0.0f32);
        let (mut drift, mut kick, mut gate, mut spark) = (0.0f32, 0.0f32, 1.0f32, 0.0f32);
        let kick_fall = (-1.0 / (0.0016 * RATE as f32)).exp();
        let spark_fall = (-1.0 / (0.0007 * RATE as f32)).exp();
        let dt = 1.0 / RATE as f32;
        for (i, o) in out.iter_mut().enumerate() {
            let t = i as f32 * dt;
            let noise = rng.next();
            // 1. Le claquement et ses répliques : plein bruit, très bref.
            let mut env = 1.5 * (t / 0.0003).min(1.0) * (-t / 0.006).exp();
            for &(at, force) in cracks.iter().take(count) {
                if t >= at {
                    env += force * (-(t - at) / 0.0035).exp();
                }
            }
            let snap = (noise * 0.6 + svf(&mut bright, noise, tone, 0.6)) * env;
            // 2. Le fouet : un sifflement qui plonge de l'aigu au grave.
            let w = (t / whip_len).min(1.0);
            p_whip = (p_whip + whip_from * (whip_to / whip_from).powf(w) * dt).fract();
            let whip = (TAU * p_whip).sin()
                * (t / 0.002).min(1.0)
                * (-t / (whip_len * 0.5)).exp()
                * 0.45;
            // 3. L'arc qui rugit : à chaque tour, une étincelle (un éclat de bruit de force tirée
            //    au hasard) ; la hauteur tremble et baisse un peu ; des à-coups le font vaciller.
            drift += (noise - drift) * pole(30.0);
            let fade = (t / arc_len).min(1.0);
            let hz = rip_hz * (1.0 + 0.3 * drift) * (1.0 - 0.18 * fade);
            let before = p_rip;
            p_rip = (p_rip + hz * dt).fract();
            if p_rip < before {
                kick = 0.55 + 0.45 * rng.unit();
            }
            kick *= kick_fall;
            if rng.unit() < flicker * dt {
                gate = if rng.unit() < 0.3 { 0.2 } else { 0.65 + 0.35 * rng.unit() };
            }
            let life = (t / 0.003).min(1.0)
                * if t < arc_len { 1.0 } else { (-(t - arc_len) / 0.045).exp() };
            let rip = noise * kick;
            let roar = (svf(&mut band, rip, rip_band, 0.7) * 1.3 + rip * 0.45
                + svf(&mut hum, 2.0 * p_rip - 1.0, 420.0, 0.9) * 0.5)
                * life
                * gate;
            // 4. Les étincelles qui crépitent, de moins en moins souvent et de moins en moins
            //    fort (plus aucune passé l'arc).
            let dying = (-t / 0.3).exp();
            if t < arc_len + 0.15 && rng.unit() < sparks * dying * dt {
                spark = (0.5 + 0.5 * rng.unit()) * dying.sqrt();
            }
            spark *= spark_fall;
            let crackle = svf(&mut fizz, noise, 5200.0, 1.1) * spark * 1.4;
            // 5. Le coup sourd, qui descend dans le grave.
            p_boom = (p_boom + boom * (1.35 - 0.7 * (t / 0.35).min(1.0)) * dt).fract();
            let thump = (TAU * p_boom).sin() * (t / 0.003).min(1.0) * (-t / 0.15).exp() * 0.95;
            *o += snap + whip + roar + crackle + thump;
        }
        // Le roulement finit en douceur (pas de coupure).
        let fade = (RATE as usize / 8).min(n);
        for (i, v) in out[n - fade..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / fade as f32;
        }
        finish_short(out)
    }

    /// (v281) Seau qui se remplit (`fill`) ou qu'on vide, d'eau ou de lave (`lava`) : un
    /// glouglou de bulles (chacune une petite note qui monte vite et s'éteint, de plus en plus
    /// aiguës quand le seau se remplit, de plus en plus graves quand on le vide), le souffle du
    /// fluide qui coule, un petit coup sur le métal au début ; la lave plus grave, aux bulles
    /// plus lentes et plus grosses, qui craque. Un tiers à deux tiers de seconde ; tirés de
    /// `seed` : durée, hauteurs, bulles, timbre du métal.
    pub fn bucket(seed: u32, fill: bool, lava: bool) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(3_032_354_929) | 1);
        let secs = if lava {
            0.5 + 0.15 * rng.unit()
        } else {
            0.34 + 0.12 * rng.unit()
        };
        let (lo, hi) = if lava { (110.0, 300.0) } else { (320.0, 950.0) };
        let (from, to) = if fill { (lo, hi) } else { (hi, lo) };
        let (from, to) = (from * (0.85 + 0.3 * rng.unit()), to * (0.85 + 0.3 * rng.unit()));
        let per_s = if lava { 18.0 } else { 55.0 } * (0.8 + 0.4 * rng.unit());
        let life = if lava { 0.045 } else { 0.018 };
        let metal = 1100.0 + 600.0 * rng.unit();
        let n = (secs * RATE as f32) as usize;
        let dt = 1.0 / RATE as f32;
        // Bulles en cours : (phase, hauteur, âge, durée, force).
        let mut live: Vec<(f32, f32, f32, f32, f32)> = Vec::new();
        let (mut pour, mut fry) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
        let mut pop = 0.0f32;
        let s = (0..n)
            .map(|i| {
                let t = i as f32 * dt;
                let k = t / secs;
                let noise = rng.next();
                let env = (t / 0.015).min(1.0) * (1.0 - k).powf(if fill { 0.7 } else { 1.3 });
                if live.len() < 10 && rng.unit() < per_s * dt * (0.3 + env) {
                    let hz = from * (to / from).powf(k) * (0.75 + 0.5 * rng.unit());
                    let len = life * (0.6 + 0.8 * rng.unit());
                    live.push((0.0, hz, 0.0, len, (0.5 + 0.5 * rng.unit()) * env.max(0.2)));
                }
                // Chaque bulle : une note qui monte vite et s'éteint.
                let mut glug = 0.0;
                for b in live.iter_mut() {
                    let u = b.2 / b.3;
                    b.0 = (b.0 + b.1 * (1.0 + 1.2 * u) * dt).fract();
                    glug += (TAU * b.0).sin() * b.4 * (u / 0.08).min(1.0) * (-u * 3.0).exp();
                    b.2 += dt;
                }
                live.retain(|b| b.2 < b.3 * 2.0);
                let flow = svf(&mut pour, noise, if lava { 380.0 } else { 900.0 }, 0.9) * env * 0.5;
                // Le seau : un petit coup sur le métal.
                let clank = ((TAU * metal * t).sin() + 0.5 * (TAU * metal * 2.7 * t).sin())
                    * (-t / 0.03).exp()
                    * 0.25;
                // La lave : quelques craquements, de plus en plus rares.
                if lava && rng.unit() < 25.0 * (1.0 - k) * dt {
                    pop = 0.7 + 0.3 * rng.unit();
                }
                pop *= 0.992;
                let crackle = svf(&mut fry, noise, 4200.0, 1.0) * pop * pop * 0.35;
                glug + flow + clank + crackle
            })
            .collect();
        finish_short(s)
    }

    /// (v498) Scie : deux ou trois coups de lame dans le bois, aller et retour (l'aller, poussé,
    /// un peu plus fort et plus grave). Chaque coup : un frottement de dents (du bruit haché à
    /// la cadence des dents qui passent, plus vite au milieu du coup qu'à ses bouts), qui fait
    /// chanter la lame (deux résonances fixes : c'est toujours la même scie) sur le corps sourd
    /// du bloc. Un tiers à une demi-seconde ; tirés de `seed` : nombre de coups, leur durée,
    /// leur vitesse, l'écart entre eux. Jamais deux fois le même.
    pub fn saw(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(2_246_822_519) | 1);
        let strokes = if rng.unit() < 0.6 { 2 } else { 3 };
        // Les coups : (début, durée, vitesse des dents, force).
        let mut plan = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 3];
        let mut at = 0.005;
        for (k, p) in plan.iter_mut().take(strokes).enumerate() {
            let len = 0.11 + 0.06 * rng.unit();
            let teeth = 150.0 + 70.0 * rng.unit();
            let push = k % 2 == 0;
            *p = (
                at,
                len,
                if push { teeth * 0.9 } else { teeth },
                if push { 1.0 } else { 0.8 },
            );
            at += len + 0.015 + 0.03 * rng.unit();
        }
        let secs = at + 0.04;
        let n = (secs * RATE as f32) as usize;
        let (mut ring1, mut ring2, mut body) =
            ((0.0f32, 0.0f32), (0.0f32, 0.0f32), (0.0f32, 0.0f32));
        let mut phase = 0.0f32;
        let s = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let noise = rng.next();
                // Le coup en cours (au plus un).
                let mut env = 0.0f32;
                let mut rate = 0.0f32;
                let mut force = 0.0f32;
                for &(start, len, teeth, f) in plan.iter().take(strokes) {
                    if t >= start && t < start + len {
                        let u = (t - start) / len;
                        // Monte vite, tient, retombe : la lame part, file, s'arrête.
                        env = (u / 0.12).min(1.0) * ((1.0 - u) / 0.2).min(1.0);
                        // Plus vite au milieu du coup.
                        rate = teeth * (0.55 + 0.45 * (std::f32::consts::PI * u).sin());
                        force = f;
                    }
                }
                phase = (phase + rate / RATE as f32).fract();
                // Chaque dent qui passe : un petit choc, puis le frottement qui s'éteint.
                let tooth = (-phase * 7.0).exp();
                let rasp = noise * (0.35 + 0.65 * tooth) * env * force;
                let blade = svf(&mut ring1, rasp, 2350.0, 0.06) * 0.55
                    + svf(&mut ring2, rasp, 4100.0, 0.08) * 0.35;
                let thud = svf(&mut body, rasp, 260.0, 0.4) * 0.6;
                rasp * 0.25 + blade + thud
            })
            .collect();
        finish_short(s)
    }

    /// (v269) Morsure gélatineuse : un coup de mâchoire mou (un choc grave, étouffé), puis de
    /// la gelée qui cède et qu'on aspire : des bulles de bruit dans une bande étroite qui
    /// glisse vers le grave en tremblant, et un sifflement mouillé qui descend avec elles. Un
    /// tiers à une demi-seconde ; tirés de `seed` : durée, hauteurs, nombre, place et force
    /// des bulles, vitesse du tremblement. Jamais deux fois la même.
    pub fn squelch(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(1_597_334_677) | 1);
        let secs = 0.32 + 0.2 * rng.unit();
        let thump = 95.0 + 45.0 * rng.unit();
        let (top, low) = (1100.0 + 600.0 * rng.unit(), 260.0 + 140.0 * rng.unit());
        let wobble = 9.0 + 9.0 * rng.unit();
        let slurp = 420.0 + 200.0 * rng.unit();
        // Bulles : (instant, force, durée).
        let mut bubbles = [(0.0f32, 0.0f32, 0.0f32); 7];
        let count = 4 + (rng.unit() * 3.99) as usize;
        for (k, b) in bubbles.iter_mut().take(count).enumerate() {
            let at = 0.02 + (k as f32 + rng.unit()) / count as f32 * (secs - 0.1);
            *b = (at, 0.45 + 0.55 * rng.unit(), 0.025 + 0.04 * rng.unit());
        }
        let n = (secs * RATE as f32) as usize;
        let (mut wet, mut air) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
        let (mut p1, mut p2) = (0.0f32, 0.0f32);
        let s = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let k = t / secs;
                let noise = rng.next();
                let mut env = 0.0f32;
                for &(at, force, len) in bubbles.iter().take(count) {
                    if t >= at {
                        let u = t - at;
                        env += force * (u / 0.004).min(1.0) * (-u / len).exp();
                    }
                }
                // La bande glisse du haut vers le bas en tremblant.
                let shake = 1.0 + 0.35 * (TAU * wobble * t).sin();
                let hz = (top + (low - top) * k.sqrt()) * shake;
                let goo = svf(&mut wet, noise, hz, 0.22) * env * 1.6;
                let hiss = svf(&mut air, noise, 2600.0, 0.9) * env * 0.12;
                p1 = (p1 + thump * (1.0 - 0.4 * k) / RATE as f32).fract();
                let chomp = (TAU * p1).sin() * (-t / 0.035).exp() * 0.8;
                p2 = (p2 + slurp * (1.0 - 0.55 * k) * shake / RATE as f32).fract();
                let suck = (TAU * p2).sin() * env * 0.22;
                chomp + goo + hiss + suck
            })
            .collect();
        finish_short(s)
    }

    /// (v269) La voix de L'Évidé : un grognement (une gorge grave et râpeuse qui enfle,
    /// tremble et retombe) ou, une fois sur trois, un rire (la même gorge, hachée en cinq à
    /// huit éclats qui descendent). Une voix de cordes lâches (une dent de scie grave dont
    /// la hauteur tremble), deux résonances de bouche, un souffle, un gargouillis de gelée.
    /// Une à deux secondes ; tirés de `seed` : rire ou grognement, hauteur, voyelle, durée,
    /// rythme. Jamais deux fois la même.
    pub fn growl(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(2_891_336_453) | 1);
        let laugh = rng.unit() < 0.34;
        let secs = if laugh { 1.0 + 0.7 * rng.unit() } else { 1.1 + 0.9 * rng.unit() };
        let pitch = if laugh { 105.0 + 45.0 * rng.unit() } else { 52.0 + 30.0 * rng.unit() };
        let (f1, f2) = (430.0 + 260.0 * rng.unit(), 950.0 + 500.0 * rng.unit());
        let tremble = 5.0 + 4.0 * rng.unit();
        let beat = 0.15 + 0.07 * rng.unit();
        let gurgle = 18.0 + 14.0 * rng.unit();
        let n = (secs * RATE as f32) as usize;
        let (mut a, mut b, mut c) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32), (0.0f32, 0.0f32));
        let (mut phase, mut rough) = (0.0f32, 0.0f32);
        let s = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let k = t / secs;
                let noise = rng.next();
                // La hauteur tremble (bruit lent) et retombe à la fin.
                rough += (noise - rough) * pole(40.0);
                let fall = if laugh { 1.0 - 0.3 * k } else { 1.0 - 0.18 * k * k };
                let hz = pitch * fall * (1.0 + 0.9 * rough);
                phase = (phase + hz / RATE as f32).fract();
                // Dent de scie adoucie + impulsion à chaque fermeture des cordes.
                let saw = 2.0 * phase - 1.0;
                let pulse = (-phase * 9.0).exp();
                let voice = 0.6 * saw + 0.9 * pulse;
                let env = if laugh {
                    // Des éclats : « ha, ha, ha », de plus en plus faibles.
                    let u = (t / beat).fract();
                    let ha = if u < 0.62 { (std::f32::consts::PI * u / 0.62).sin().powi(2) } else { 0.0 };
                    ha * (1.0 - 0.55 * k) * (t / 0.03).min(1.0)
                } else {
                    let swell = (k / 0.18).min(1.0) * ((1.0 - k) / 0.3).min(1.0);
                    swell * (0.7 + 0.3 * (TAU * tremble * t).sin())
                };
                let mouth = svf(&mut a, voice, f1, 0.35) + 0.7 * svf(&mut b, voice, f2, 0.3);
                let breath = svf(&mut c, noise, 330.0, 0.5)
                    * (0.25 + 0.2 * (TAU * gurgle * t).sin().max(0.0));
                (mouth + 0.25 * voice + breath) * env
            })
            .collect();
        finish_short(s)
    }

    /// (v247) Objet lancé : un petit souffle (bruit en bande qui monte de 700 à 2 200 Hz puis
    /// redescend), et un léger coup grave au départ ; tirés de `seed` : durée (110 à 170 ms),
    /// bande, éclat.
    pub fn toss(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(3_266_489_917) | 1);
        let secs = 0.11 + 0.06 * rng.unit();
        let lo = 600.0 + 250.0 * rng.unit();
        let hi = 1800.0 + 900.0 * rng.unit();
        let q = 0.5 + 0.4 * rng.unit();
        let n = (secs * RATE as f32) as usize;
        let mut st = (0.0f32, 0.0f32);
        let mut phase = 0.0f32;
        let s = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let k = t / secs;
                // Montée puis descente de la bande, comme l'objet qui passe devant l'oreille.
                let hump = (std::f32::consts::PI * k).sin();
                let hz = lo + (hi - lo) * hump;
                let env = hump.powf(1.5);
                let whoosh = svf(&mut st, rng.next(), hz, q) * env;
                phase += TAU * 150.0 / RATE as f32;
                let thump = phase.sin() * (-t / 0.012).exp() * 0.35;
                whoosh + thump
            })
            .collect();
        finish_short(s)
    }

    /// (v247) Objet qui brûle dans la lave : un « pff » grave au départ, puis un grésillement
    /// aigu qui s'éteint, semé de petits craquements ; tirés de `seed` : durée (0,5 à 0,8 s),
    /// grain du grésillement, craquements.
    pub fn sizzle(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(2_654_435_769) | 1);
        let secs = 0.5 + 0.3 * rng.unit();
        let hz = 3500.0 + 2500.0 * rng.unit();
        let pops = 25.0 + 30.0 * rng.unit();
        let n = (secs * RATE as f32) as usize;
        let mut st = (0.0f32, 0.0f32);
        let mut low = (0.0f32, 0.0f32);
        let mut pop = 0.0f32;
        let s = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let env = (t / 0.01).min(1.0) * (-t / (secs * 0.4)).exp();
                let hiss = svf(&mut st, rng.next(), hz, 1.2) * env;
                let fwump = svf(&mut low, rng.next(), 180.0, 0.7) * (-t / 0.06).exp() * 2.5;
                if rng.unit() < pops / RATE as f32 {
                    pop = 1.0;
                }
                pop *= 0.992;
                let crack = rng.next() * pop * pop * 0.8;
                hiss + fwump + crack
            })
            .collect();
        finish_short(s)
    }

    /// (v226) Petit air joyeux du personnage caché trouvé : quatre ou cinq notes qui montent
    /// (accord majeur ou suspendu, dans l'un des ordres prévus), la dernière tenue ; tirés de
    /// `seed` : la forme, la tonalité (± 3 demi-tons autour du mi), le tempo et le timbre
    /// (cloche plus ou moins claire). Jamais deux fois le même.
    pub fn found(seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed | 1);
        for _ in 0..4 {
            rng.next();
        }
        const SHAPES: [&[f32]; 5] = [
            &[0.0, 4.0, 7.0, 12.0],
            &[0.0, 7.0, 4.0, 12.0],
            &[0.0, 4.0, 7.0, 11.0, 12.0],
            &[0.0, 5.0, 9.0, 12.0],
            &[0.0, 2.0, 4.0, 7.0, 12.0],
        ];
        let shape = SHAPES[((rng.unit() * SHAPES.len() as f32) as usize).min(SHAPES.len() - 1)];
        let root = 659.3 * 2f32.powf(((rng.unit() * 7.0).floor() - 3.0) / 12.0);
        let step = 0.07 + 0.035 * rng.unit();
        let bright = 0.15 + 0.35 * rng.unit();
        let ring = 0.22 + 0.15 * rng.unit();
        let last = step * (shape.len() - 1) as f32;
        let total = last + ring * 3.5;
        let n = (RATE as f32 * total) as usize;
        let mut s = vec![0.0f32; n];
        for (k, semi) in shape.iter().enumerate() {
            let f = root * 2f32.powf(semi / 12.0);
            let at = step * k as f32;
            // Chaque note un peu plus ou moins forte, la dernière tenue plus longtemps.
            let gain = 0.75 + 0.25 * rng.unit();
            let decay = if k + 1 == shape.len() { ring * 1.6 } else { ring * 0.7 };
            let start = (at * RATE as f32) as usize;
            for (i, v) in s[start..].iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                let env = (t / 0.004).min(1.0) * (-t / decay).exp();
                if env < 1e-4 && t > 0.01 {
                    break;
                }
                let p = TAU * f * t;
                *v += gain
                    * env
                    * (p.sin() + bright * (2.0 * p).sin() + 0.5 * bright * (3.0 * p).sin());
            }
        }
        let fade = (RATE as usize / 100).min(n);
        for (i, v) in s[n - fade..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / fade as f32;
        }
        let peak = s.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        let k = 0.85 * 32767.0 / peak;
        (s.iter().map(|v| (v * k) as i16).collect(), RATE)
    }

    /// Volume du tonnerre selon la distance (blocs) : fort tout près, il faiblit sans
    /// disparaître (on entend un orage de loin).
    pub fn thunder_gain(distance: f32) -> f32 {
        (1.0 / (1.0 + distance.max(0.0) / 110.0)).max(0.12)
    }

    /// Tonnerre d'un éclair tombé à `distance` blocs.
    ///
    /// Le canal de foudre est long de plusieurs centaines de blocs : chaque morceau fait
    /// son propre claquement, qui arrive plus ou moins tard selon sa distance à l'oreille.
    /// Tout près on entend d'abord un claquement sec et ses répliques (les morceaux les
    /// plus proches, presque ensemble), puis le roulement des morceaux lointains et de
    /// leurs échos ; au loin l'air a mangé les aigus : il ne reste que le roulement sourd,
    /// qui s'installe peu à peu.
    pub fn thunder(distance: f32, seed: u32) -> (Vec<i16>, u32) {
        let mut rng = Noise(seed.wrapping_mul(2_654_435_761) | 1);
        let near = (1.0 - distance / 260.0).clamp(0.0, 1.0);
        let far = (distance / 500.0).clamp(0.0, 1.0);
        let secs = 5.0 + 3.0 * far + rng.unit();
        let n = (secs * RATE as f32) as usize;
        let mut out = vec![0.0f32; n];
        // L'air mange les aigus avec la distance : 7 kHz tout près, 1 kHz à 300 blocs.
        let air = 7000.0 / (1.0 + distance / 55.0);
        // 1. Le claquement et ses répliques (tout près seulement).
        if near > 0.0 {
            burst(&mut out, &mut rng, 0.0, 1.0 * near, 0.0012, 0.05, air);
            for _ in 0..2 + (6.0 * near) as usize {
                let at = 0.03 + 0.45 * rng.unit() * rng.unit();
                let gain = (0.2 + 0.5 * rng.unit()) * near;
                let decay = 0.02 + 0.05 * rng.unit();
                let hz = air * (0.6 + 0.4 * rng.unit());
                burst(&mut out, &mut rng, at, gain, 0.002, decay, hz);
            }
        }
        // 2. Le roulement : les claquements des morceaux plus lointains et leurs échos, de
        //    plus en plus tardifs, faibles et sourds.
        let spread = 1.6 + 2.4 * far + 1.2 * rng.unit();
        for _ in 0..26 + (rng.unit() * 14.0) as usize {
            let late = rng.unit().powf(1.4);
            let at = 0.04 + 0.5 * far + spread * late;
            let gain = (0.3 - 0.2 * late) * (0.5 + 0.5 * rng.unit()) * (1.0 - 0.35 * near);
            let attack = 0.02 + 0.05 * rng.unit() + 0.05 * far;
            let decay = 0.18 + 0.5 * rng.unit();
            let hz = (air * (0.5 - 0.35 * late)).max(90.0);
            burst(&mut out, &mut rng, at, gain, attack, decay, hz);
        }
        // 3. Le grondement de fond : un bruit très grave qui roule (son niveau ondule) et
        //    s'éteint lentement.
        let a = pole(60.0 + 50.0 * (1.0 - far));
        let k = 0.2 / kept(a);
        let (mut y1, mut y2) = (0.0f32, 0.0f32);
        let (wobble, phase) = (2.2 + 3.0 * rng.unit(), rng.unit() * TAU);
        for (i, o) in out.iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            let env = (t / (0.25 + 0.6 * far)).min(1.0) * (-t / (secs * 0.36)).exp();
            let roll = 0.72 + 0.28 * (TAU * wobble * t + phase).sin() * (TAU * 0.47 * t).cos();
            y1 += a * (rng.next() - y1);
            y2 += a * (y1 - y2);
            *o += y2 * k * env * roll;
        }
        (finish(out), RATE)
    }

    /// Met le son à l'échelle (crête à 90 %), fond sa fin, et le passe en entiers 16 bits.
    fn finish(mut s: Vec<f32>) -> Vec<i16> {
        let n = s.len();
        let fade = (RATE as usize / 2).min(n);
        for (i, v) in s[n - fade..].iter_mut().enumerate() {
            *v *= 1.0 - i as f32 / fade as f32;
        }
        let peak = s.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        let k = 0.9 * 32767.0 / peak;
        s.iter().map(|v| (v * k) as i16).collect()
    }

    /// Boucle de pluie (7 s, sans raccord) : le chuintement des gouttes dans l'air et sur
    /// le sol (bruit entre 0,9 et 6,5 kHz), le fond sourd de l'averse au loin, et le
    /// crépitement des gouttes proches (de brefs « plic » aigus, serrés).
    pub fn rain_loop() -> (Vec<i16>, u32) {
        let n = 7 * RATE as usize;
        // Une demi-seconde de plus, fondue avec le début : la boucle se referme sans
        // raccord.
        let extra = RATE as usize / 2;
        let mut rng = Noise(0x9a17_3d05);
        let mut raw = vec![0.0f32; n + extra];
        let (lo, hi, deep) = (pole(900.0), pole(6500.0), pole(420.0));
        let (mut l1, mut h1, mut h2, mut d1, mut d2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for (i, o) in raw.iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            let w = rng.next();
            // Chuintement : au-dessus de 0,9 kHz (le bruit moins sa partie grave), sous
            // 6,5 kHz.
            l1 += lo * (w - l1);
            h1 += hi * ((w - l1) - h1);
            h2 += hi * (h1 - h2);
            // Fond sourd, qui respire lentement (périodes entières sur la boucle).
            d1 += deep * (rng.next() - d1);
            d2 += deep * (d1 - d2);
            let breath =
                1.0 + 0.25 * (TAU * t * 2.0 / 7.0).sin() + 0.15 * (TAU * t * 5.0 / 7.0).cos();
            *o = h2 * 0.9 + d2 * 2.4 * breath;
        }
        // Gouttes proches : 150 par seconde, chacune un « plic » de quelques millisecondes.
        let drops = 150 * (n + extra) / RATE as usize;
        for _ in 0..drops {
            let at = (rng.unit() * (n + extra) as f32) as usize;
            let hz = 1800.0 + 4200.0 * rng.unit() * rng.unit();
            let decay = 0.0015 + 0.004 * rng.unit();
            let gain = 0.5 * rng.unit().powi(3);
            let len = (decay * 7.0 * RATE as f32) as usize;
            for i in 0..len {
                let Some(o) = raw.get_mut(at + i) else {
                    break;
                };
                let t = i as f32 / RATE as f32;
                *o += (TAU * hz * t).sin() * (-t / decay).exp() * gain;
            }
        }
        let mut out = raw[..n].to_vec();
        for i in 0..extra {
            let k = i as f32 / extra as f32;
            // (Deux bruits sans lien : fondu à puissance constante.)
            out[i] = raw[i] * (k * TAU / 4.0).sin() + raw[n + i] * (k * TAU / 4.0).cos();
        }
        let peak = out.iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        let k = 0.9 * 32767.0 / peak;
        (out.iter().map(|v| (v * k) as i16).collect(), RATE)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn rms(s: &[i16]) -> f32 {
            (s.iter().map(|v| (*v as f32).powi(2)).sum::<f32>() / s.len().max(1) as f32).sqrt()
        }

        /// (v266) Le petit éclair de 8 blocs : « un petit coup sec ». Un cinquième de seconde
        /// au plus, le plus fort tout au début, presque toute sa force dans les 60 premières
        /// millisecondes (pas de roulement, pas de bourdonnement), jamais deux fois le même.
        #[test]
        fn the_short_arc_is_a_brief_dry_crack() {
            let (a, rate) = crack(1);
            let (b, _) = crack(2);
            assert_eq!(rate, RATE);
            let secs = a.len() as f32 / rate as f32;
            assert!((0.16..=0.23).contains(&secs), "{secs}");
            let peak = a.iter().map(|v| v.unsigned_abs()).max().unwrap();
            let at = a.iter().position(|v| v.unsigned_abs() == peak).unwrap();
            assert!(peak > 28_000 && at < rate as usize / 100, "crête à {at}");
            let energy = |s: &[i16]| s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
            let early = energy(&a[..rate as usize * 60 / 1000]) / energy(&a);
            assert!(early > 0.9, "{early}");
            assert_ne!(a, b);
            assert!(a.len() != b.len() || a.iter().zip(&b).any(|(x, y)| x != y));
        }

        /// (v269) La morsure gélatineuse dure un tiers à une demi-seconde, la voix de
        /// L'Évidé une à deux secondes ; ni l'une ni l'autre n'est deux fois la même, et la
        /// voix est plus grave que la morsure.
        #[test]
        fn the_jelly_bite_and_the_voice_of_the_evide_are_never_the_same_twice() {
            for seed in 1..40u32 {
                let (a, rate) = squelch(seed);
                let (b, _) = squelch(seed + 1000);
                assert_eq!(rate, RATE);
                let secs = a.len() as f32 / rate as f32;
                assert!((0.31..=0.53).contains(&secs), "{secs}");
                assert!(a.iter().map(|v| v.unsigned_abs()).max().unwrap() > 28_000);
                assert!(a.len() != b.len() || a != b);
                let (g, _) = growl(seed);
                let (h, _) = growl(seed + 1000);
                let secs = g.len() as f32 / rate as f32;
                assert!((0.99..=2.01).contains(&secs), "{secs}");
                assert!(g.iter().map(|v| v.unsigned_abs()).max().unwrap() > 28_000);
                assert!(g.len() != h.len() || g != h);
                assert!(rms(&g) > 1500.0, "voix trop faible : {}", rms(&g));
                assert!(brightness(&g) < brightness(&a), "graine {seed}");
            }
        }

        /// Part des aigus : niveau de ce qui change d'un échantillon au suivant, rapporté
        /// au niveau du son (un son grave change lentement).
        fn brightness(s: &[i16]) -> f32 {
            let d: Vec<i16> = s.windows(2).map(|w| w[1].saturating_sub(w[0])).collect();
            rms(&d) / rms(s).max(1.0)
        }

        /// Tout près : un claquement sec, tout de suite, puis le roulement. Au loin : pas
        /// de claquement, un roulement sourd qui monte peu à peu, plus long.
        #[test]
        fn thunder_cracks_nearby_and_rumbles_far_away() {
            let ms = RATE as usize / 1000;
            let (near, rate) = thunder(15.0, 7);
            let (far, _) = thunder(700.0, 7);
            assert_eq!(rate, RATE);
            for s in [&near, &far] {
                let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
                assert!((29_000..=29_500).contains(&peak), "crête {peak}");
                assert_eq!(*s.last().unwrap(), 0, "fini en fondu");
                let mean = s.iter().map(|v| *v as f64).sum::<f64>() / s.len() as f64;
                assert!(mean.abs() < 400.0, "pas de décalage ({mean})");
            }
            assert!(near.len() >= 5 * RATE as usize && far.len() > near.len() + RATE as usize);
            // Le claquement : la crête dans les 30 premières millisecondes, bien plus fort
            // que la suite.
            let crack = rms(&near[..30 * ms]);
            let tail = rms(&near[1500 * ms..2500 * ms]);
            assert!(crack > tail * 2.5, "claquement {crack}, suite {tail}");
            assert!(near[..30 * ms].iter().any(|v| v.unsigned_abs() > 20_000));
            // Au loin : rien de sec au départ, le plus fort vient après.
            let start = rms(&far[..100 * ms]);
            let later = rms(&far[800 * ms..2800 * ms]);
            assert!(later > start * 3.0, "départ {start}, suite {later}");
            // Et c'est bien plus sourd.
            assert!(
                brightness(&near[..200 * ms]) > brightness(&far[800 * ms..2800 * ms]) * 4.0,
                "{} contre {}",
                brightness(&near[..200 * ms]),
                brightness(&far[800 * ms..2800 * ms])
            );
            // Chaque éclair a son tonnerre ; le même éclair, le même.
            assert_ne!(thunder(15.0, 8).0, near);
            assert_eq!(thunder(15.0, 7).0, near);
            assert!(thunder_gain(0.0) > 0.99 && thunder_gain(110.0) < 0.51);
            assert!(thunder_gain(5000.0) >= 0.12, "un orage s'entend de loin");
        }

        /// La pluie : un son régulier d'un bout à l'autre, plein d'aigus, qui se referme
        /// sur lui-même sans raccord.
        #[test]
        fn rain_is_a_steady_seamless_loop() {
            let (s, rate) = rain_loop();
            assert_eq!((s.len(), rate), (7 * RATE as usize, RATE));
            let level = rms(&s);
            assert!(level > 2500.0 && level < 12_000.0, "niveau {level}");
            // Régulière : chaque demi-seconde au même niveau, à 25 % près.
            for c in s.chunks(RATE as usize / 2) {
                let r = rms(c) / level;
                assert!((0.75..1.25).contains(&r), "demi-seconde à {r}");
            }
            assert!(brightness(&s) > 0.35, "chuintante ({})", brightness(&s));
            // Le raccord : la fin et le début s'enchaînent comme deux instants voisins
            // (pas de saut plus grand que ceux du son lui-même).
            let jump = (s[0] as i32 - s[s.len() - 1] as i32).abs();
            let usual = s
                .windows(2)
                .map(|w| (w[1] as i32 - w[0] as i32).abs())
                .max()
                .unwrap();
            assert!(
                jump <= usual,
                "saut de {jump} au raccord (au plus {usual} ailleurs)"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v519) Ce qu'on entend d'un canal : où le son commence (en images de la sortie), combien
    /// d'images il dure, et sa hauteur (par ses passages à zéro).
    fn heard(chan: &[f32], rate: u32) -> (usize, usize, f32) {
        let start = chan
            .iter()
            .position(|v| v.abs() > 1e-3)
            .expect("rien entendu");
        let end = chan.len() - chan.iter().rev().position(|v| v.abs() > 1e-3).unwrap();
        let seg = &chan[start..end];
        let crossings = seg
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        (
            start,
            seg.len(),
            crossings as f32 / 2.0 / (seg.len() as f32 / rate as f32),
        )
    }

    fn tone(n: usize, hz: f32, rate: u32) -> Vec<i16> {
        (0..n)
            .map(|i| {
                ((i as f32 * hz / rate as f32 * std::f32::consts::TAU).sin() * 12_000.0) as i16
            })
            .collect()
    }

    /// (v519) La file d'une voix s'est vidée (le réseau n'est jamais régulier), puis un paquet
    /// arrive : il garde sa hauteur et sa durée. Par la conversion de rodio 0.19, il était lu
    /// à 44,1 kHz au lieu de 16 (la cadence du silence que rodio glisse dans une file vide) :
    /// plus de deux fois trop court et trop aigu (« des fois haumax m'entendait avec une voix
    /// aiguë », Viendax, 13 décembre).
    #[test]
    fn une_voix_apres_un_silence_garde_sa_hauteur() {
        const OUT: u32 = 48_000;
        // Un paquet léger (40 ms à 16 kHz) d'un son à 500 Hz.
        let packet = tone(minelib_net::voice::LIGHT, 500.0, minelib_net::voice::RATE);
        let play = |out: &mut dyn Iterator<Item = f32>, sink: &Sink| -> Vec<f32> {
            // La file a tourné à vide un moment (ses silences), puis le paquet arrive.
            for _ in 0..3000 {
                out.next();
            }
            sink.append(rodio::buffer::SamplesBuffer::new(
                1,
                minelib_net::voice::RATE,
                packet.clone(),
            ));
            (0..OUT as usize / 5)
                .map(|_| {
                    let left = out.next().unwrap();
                    out.next();
                    left
                })
                .collect()
        };
        let (sink, queue) = Sink::new_idle();
        let (_, len, hz) = heard(&play(&mut Uniform::new(queue, OUT, 2), &sink), OUT);
        assert!(
            (len as i64 - 1920).abs() <= 6,
            "40 ms à 48 kHz : {len} images"
        );
        assert!((hz - 500.0).abs() < 15.0, "{hz} Hz");
        // Ce que faisait la conversion de rodio (si cet essai échoue, rodio a corrigé ce
        // défaut, et `Uniform` peut céder la place).
        let (sink, queue) = Sink::new_idle();
        let mut rodio_way = rodio::source::UniformSourceIterator::<_, f32>::new(queue, 2, OUT);
        let (_, len, hz) = heard(&play(&mut rodio_way, &sink), OUT);
        assert!(len < 1300 && hz > 800.0, "rodio : {len} images, {hz} Hz");
    }

    /// (v519) Une même file passe d'un son à un autre de cadence et de canaux différents (un
    /// enregistrement à 44,1 kHz en stéréo, un son calculé à 32 kHz en mono, la voix à 16 kHz) :
    /// chacun garde sa durée, sa hauteur et ses canaux.
    #[test]
    fn chaque_son_d_une_file_garde_sa_duree_et_ses_canaux() {
        const OUT: u32 = 48_000;
        let (sink, queue) = Sink::new_idle();
        // 0,1 s à 44,1 kHz, la gauche à 300 Hz, la droite muette.
        let left = tone(4410, 300.0, 44_100);
        let stereo: Vec<i16> = left.iter().flat_map(|&l| [l, 0]).collect();
        sink.append(rodio::buffer::SamplesBuffer::new(2, 44_100, stereo));
        sink.append(rodio::source::Zero::<i16>::new_samples(1, 44_100, 2205));
        // 0,05 s à 32 kHz en mono, à 600 Hz.
        sink.append(rodio::buffer::SamplesBuffer::new(
            1,
            32_000,
            tone(1600, 600.0, 32_000),
        ));
        sink.append(rodio::source::Zero::<i16>::new_samples(1, 44_100, 2205));
        // 0,04 s de voix.
        sink.append(rodio::buffer::SamplesBuffer::new(
            1,
            16_000,
            tone(640, 500.0, 16_000),
        ));
        let mut out = Uniform::new(queue, OUT, 2);
        let all: Vec<f32> = (0..OUT as usize * 2 * 3 / 10)
            .map(|_| out.next().unwrap())
            .collect();
        let l: Vec<f32> = all.iter().step_by(2).copied().collect();
        let r: Vec<f32> = all.iter().skip(1).step_by(2).copied().collect();
        // L'enregistrement : 4 800 images, à gauche seulement.
        let (s1, n1, hz1) = heard(&l[..5600], OUT);
        assert!(s1 <= 2 && (n1 as i64 - 4800).abs() <= 6, "{s1} {n1}");
        assert!((hz1 - 300.0).abs() < 10.0, "{hz1}");
        assert!(r[..4800].iter().all(|v| v.abs() < 1e-6));
        // Le son calculé (après 50 ms de silence) : 2 400 images, des deux côtés.
        let (s2, n2, hz2) = heard(&l[5600..11_000], OUT);
        assert!(((5600 + s2) as i64 - 7200).abs() <= 4, "{s2}");
        assert!((n2 as i64 - 2400).abs() <= 6, "{n2}");
        assert!((hz2 - 600.0).abs() < 15.0, "{hz2}");
        assert!(l[7300..9500]
            .iter()
            .zip(&r[7300..9500])
            .all(|(a, b)| (a - b).abs() < 1e-6));
        // La voix (après 50 ms de silence) : 1 920 images.
        let (s3, n3, hz3) = heard(&l[11_000..], OUT);
        assert!(((11_000 + s3) as i64 - 12_000).abs() <= 4, "{s3}");
        assert!((n3 as i64 - 1920).abs() <= 6, "{n3}");
        assert!((hz3 - 500.0).abs() < 15.0, "{hz3}");
    }

    /// (v519) Un paquet de voix qui arrive dans une file vide attend d'abord 40 ms : le suivant,
    /// un peu en retard, ne fait pas de trou.
    #[test]
    fn un_paquet_dans_une_file_vide_attend_un_peu_le_suivant() {
        let rate = minelib_net::voice::RATE;
        let (sink, queue) = Sink::new_idle();
        let mut out = Uniform::new(queue, rate, 1);
        voice_append(&sink, tone(320, 500.0, rate));
        let got: Vec<f32> = (0..rate as usize / 10)
            .map(|_| out.next().unwrap())
            .collect();
        let (start, len, _) = heard(&got, rate);
        // (Le premier échantillon du son est un zéro.)
        assert!((start as i64 - VOICE_CUSHION as i64).abs() <= 2, "{start}");
        assert!((len as i64 - 320).abs() <= 2, "{len}");
        // Le suivant, arrivé pendant que le premier joue : à la suite, sans silence devant.
        let (sink, queue) = Sink::new_idle();
        let mut out = Uniform::new(queue, rate, 1);
        voice_append(&sink, tone(320, 500.0, rate));
        let mut got: Vec<f32> = (0..800).map(|_| out.next().unwrap()).collect();
        voice_append(&sink, tone(320, 500.0, rate));
        got.extend((0..800).map(|_| out.next().unwrap()));
        let (start, len, _) = heard(&got, rate);
        assert!((start as i64 - VOICE_CUSHION as i64).abs() <= 2, "{start}");
        assert!((len as i64 - 640).abs() <= 2, "{len}");
    }

    /// (v355) Les bruits des autres, de plus en plus bas avec la distance, jusqu'à rien à la
    /// portée (64 blocs ; 28 en FPS) ; la garde coupe les sons le temps qu'elle vit.
    #[test]
    fn la_distance_baisse_les_bruits_des_autres_jusqu_a_rien() {
        assert_eq!(distance_gain(0.0, HEAR_RANGE), 1.0);
        assert!((distance_gain(32.0, HEAR_RANGE) - 0.25).abs() < 1e-6);
        assert_eq!(distance_gain(64.0, HEAR_RANGE), 0.0);
        assert_eq!(distance_gain(90.0, HEAR_RANGE), 0.0);
        assert_eq!(distance_gain(28.0, HEAR_RANGE_FPS), 0.0);
        assert!(distance_gain(10.0, HEAR_RANGE_FPS) > 0.4);
        assert_eq!(mob_gain(70.0), 0.0);
        assert!(!muet());
        {
            let _g = muted_scope(true);
            assert!(muet());
            let _h = muted_scope(false);
            assert!(muet());
        }
        assert!(!muet());
    }

    /// (v445) « J'entends le son de L'Évidé trop fort quand il est à mi-distance ou plus » :
    /// rien ne change jusqu'à 10 blocs ; au-delà, deux fois moins tous les 10 blocs de plus,
    /// et plus rien à 48 blocs ; toujours de moins en moins fort en s'éloignant.
    #[test]
    fn l_evide_s_entend_moins_de_mi_distance_a_loin() {
        assert_eq!(mob_gain(0.0), 1.0);
        assert!((mob_gain(5.0) - 0.8).abs() < 1e-6, "de près : comme avant");
        assert!((mob_gain(10.0) - 0.5).abs() < 1e-6);
        assert!((mob_gain(20.0) - 0.1).abs() < 1e-4);
        assert!((mob_gain(30.0) - 0.025).abs() < 1e-4);
        assert!(mob_gain(40.0) < 0.0075);
        assert_eq!(mob_gain(48.0), 0.0);
        let mut avant = f32::MAX;
        for k in 0..700 {
            let g = mob_gain(k as f32 * 0.1);
            assert!(g <= avant, "à {} blocs", k as f32 * 0.1);
            avant = g;
        }
    }

    /// (v220) Le crépitement de l'éclair tenu : de vrais craquements (ni silence ni
    /// saturation), jamais deux fois la même chose (deux demi-secondes de suite diffèrent,
    /// deux éclairs aussi), sourd (v222), et entendu jusqu'à `ZEUS_HEAR` blocs seulement.
    #[test]
    fn the_crackle_never_repeats() {
        let half = synth::RATE as usize / 2;
        let a: Vec<i16> = Crackle::new(7).take(half * 6).collect();
        let b: Vec<i16> = Crackle::new(8).take(half * 6).collect();
        let peak = a.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 3_000 && peak < i16::MAX as u16, "pic {peak}");
        // Des silences entre les craquements (ce n'est pas un souffle continu).
        let quiet = a.iter().filter(|v| v.unsigned_abs() < 200).count();
        assert!(quiet > a.len() / 4, "silences : {quiet}");
        for w in 0..5 {
            assert_ne!(
                a[w * half..(w + 1) * half],
                a[(w + 1) * half..(w + 2) * half]
            );
        }
        assert_ne!(a, b);
        // (v222) Sourd : la fréquence moyenne (d'après la pente du signal) reste sous
        // 1 200 Hz (plus de 5 kHz pour les claquements secs de la v220).
        let x: Vec<f64> = a.iter().map(|&v| v as f64).collect();
        let e: f64 = x.iter().map(|v| v * v).sum();
        let d: f64 = x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
        let hz = synth::RATE as f64 / std::f64::consts::TAU * (d / e).sqrt();
        assert!(hz < 1_200.0, "trop aigu : {hz:.0} Hz");
        assert_eq!(crackle_gain(0.0), 1.0);
        assert!(crackle_gain(5.0) > 0.2 && crackle_gain(5.0) < 0.3);
        assert_eq!(crackle_gain(ZEUS_HEAR), 0.0);
        assert_eq!(crackle_gain(30.0), 0.0);
    }

    /// (v234) Curseur de la météo, et menu ouvert par-dessus la partie.
    #[test]
    fn the_weather_has_its_own_volume_and_hushes_in_menus() {
        set_weather_volume(0.4);
        assert_eq!(weather_gain(), 0.4);
        weather_hush(true);
        assert_eq!(weather_gain(), 0.0, "menu ouvert : ni pluie ni tonnerre");
        weather_hush(false);
        assert_eq!(weather_gain(), 0.4);
        set_weather_volume(1.0);
        assert_eq!(weather_gain(), 1.0);
    }

    /// (v219) Le « pop » d'un objet ramassé : court, pas saturé, sans clic à la fin ; la
    /// pluie lue en ondulant ne s'arrête jamais et reste dans ± un demi-ton.
    #[test]
    fn the_pickup_pop_and_the_wobbling_rain() {
        let (pop, rate) = synth::pop();
        assert_eq!(rate, synth::RATE);
        assert!(pop.len() < rate as usize / 10);
        assert!(
            pop.last().is_some_and(|v| v.unsigned_abs() < 200),
            "pas de clic à la fin"
        );
        let w = Wobble::new((0..1000).map(|i| (i % 100) as i16).collect(), 1000, 0.3);
        for k in 0..200 {
            let sp = w.rate_at(k as f64 * 0.1);
            assert!(
                (2f64.powf(-0.5 / 12.0)..=2f64.powf(0.5 / 12.0)).contains(&sp),
                "{sp}"
            );
        }
        let mut w = w;
        assert!(
            (0..50_000).all(|_| w.next().is_some()),
            "la pluie ne s'arrête pas"
        );
    }

    /// (v226) Le petit air du personnage caché : court, pas saturé, sans clic à la fin, et
    /// jamais le même d'une fois à l'autre.
    #[test]
    fn the_found_jingle_changes_every_time() {
        let mut seen = Vec::new();
        for seed in [1u32, 2, 77, 4242, 99_999, 123_456_789] {
            let (pcm, rate) = synth::found(seed);
            assert_eq!(rate, synth::RATE);
            let secs = pcm.len() as f32 / rate as f32;
            assert!((0.4..2.0).contains(&secs), "{secs} s");
            let peak = pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!(peak > 20_000 && peak < 32_000, "{peak}");
            assert!(pcm.last().is_some_and(|v| v.unsigned_abs() < 200), "clic à la fin");
            assert!(!seen.contains(&pcm), "même air pour {seed}");
            seen.push(pcm);
        }
    }

    /// (v281) La décharge du petit éclair de la Foudre de Zeus : plus d'une seconde, pas saturée,
    /// sans clic à la fin, jamais la même ; plus pleine que le coup sec (qui sert désormais au
    /// coup qui touche, 10 % plus fort) ; entendue en entier jusqu'à 10 blocs.
    #[test]
    fn the_zeus_arc_is_a_blast_and_the_hit_is_the_old_crack() {
        let energy = |pcm: &[i16], secs: f32| {
            let n = ((secs * synth::RATE as f32) as usize).min(pcm.len());
            pcm[..n].iter().map(|&v| (v as f64).powi(2)).sum::<f64>()
        };
        let mut seen = Vec::new();
        for seed in [1u32, 7, 12_345, 999_999, 31_337] {
            let (pcm, rate) = synth::arc_blast(seed);
            assert_eq!(rate, synth::RATE);
            let secs = pcm.len() as f32 / rate as f32;
            assert!((1.0..1.5).contains(&secs), "{secs} s");
            let peak = pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!(peak > 25_000 && peak < 32_000, "{peak}");
            assert!(pcm.last().is_some_and(|v| v.unsigned_abs() < 200), "clic à la fin");
            let (crack, _) = synth::crack(seed);
            // Plus pleine que le coup sec : sa première demi-seconde porte deux fois plus
            // d'énergie que lui tout entier, au moins (à crête égale).
            assert!(energy(&pcm, 0.5) > 2.0 * energy(&crack, 1.0), "{seed}");
            assert!(!seen.contains(&pcm), "même décharge pour {seed}");
            seen.push(pcm);
        }
        assert!((HIT_VOLUME - 0.605).abs() < 1e-6);
        assert_eq!(arc_gain(0.0), 1.0);
        assert_eq!(arc_gain(9.0), 1.0);
        assert!((arc_gain(20.0) - 0.5).abs() < 1e-6);
        assert!((arc_gain(100.0) - 0.1).abs() < 1e-6);
    }

    /// (v281) Le seau : court, pas saturé, sans clic à la fin, jamais le même ; la lave plus
    /// longue et plus grave que l'eau ; le remplir et le vider ne sonnent pas pareil.
    #[test]
    fn the_bucket_sounds_change_every_time() {
        let pitch = |pcm: &[i16]| {
            let x: Vec<f64> = pcm.iter().map(|&v| v as f64).collect();
            let e: f64 = x.iter().map(|v| v * v).sum();
            let d: f64 = x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
            synth::RATE as f64 / std::f64::consts::TAU * (d / e).sqrt()
        };
        let mut seen = Vec::new();
        for (fill, lava) in [(true, false), (false, false), (true, true), (false, true)] {
            for seed in [3u32, 4, 99] {
                let (pcm, rate) = synth::bucket(seed, fill, lava);
                assert_eq!(rate, synth::RATE);
                let secs = pcm.len() as f32 / rate as f32;
                assert!((0.3..0.7).contains(&secs), "{secs} s");
                let peak = pcm.iter().map(|v| v.unsigned_abs()).max().unwrap();
                assert!(peak > 25_000 && peak < 32_000, "{peak}");
                assert!(pcm.last().is_some_and(|v| v.unsigned_abs() < 200), "clic à la fin");
                assert!(!seen.contains(&pcm), "même son");
                seen.push(pcm);
            }
        }
        let water = synth::bucket(7, true, false).0;
        let lava = synth::bucket(7, true, true).0;
        assert!(lava.len() > water.len());
        assert!(pitch(&lava) < pitch(&water), "la lave plus grave");
        assert_ne!(synth::bucket(7, true, false).0, synth::bucket(7, false, false).0);
    }

    /// (v217) La hauteur des sons varie un peu à chaque fois (pas plus que prévu), jamais
    /// celle du bip de la bombe.
    #[test]
    fn repeated_sounds_change_pitch_a_little() {
        let steps: Vec<f32> = (0..200).map(|_| pitch_of(Sfx::Step)).collect();
        let (lo, hi) = (2f32.powf(-1.5 / 12.0), 2f32.powf(1.5 / 12.0));
        assert!(steps.iter().all(|&p| p >= lo - 1e-4 && p <= hi + 1e-4));
        let spread = steps.iter().cloned().fold(f32::MIN, f32::max)
            - steps.iter().cloned().fold(f32::MAX, f32::min);
        assert!(spread > 0.1, "les pas varient : {spread}");
        assert!((0..50).all(|_| pitch_of(Sfx::BombBeep) == 1.0));
        assert!((0..50).all(|_| (pitch_of(Sfx::Shot(0)) - 1.0).abs() < 0.024));
    }

    /// (v195) Le plongeon part dès qu'on touche l'eau : au-dessus du dixième de sa crête
    /// (−20 dB) dans les 20 premières millisecondes, son gros (−12 dB) dans les 60. Avant,
    /// le gros du plouf n'arrivait qu'à 0,19 s : entendu 0,2 s trop tard.
    #[test]
    fn the_splash_starts_at_once() {
        let bytes = FILES.iter().find(|x| x.0 == "splash").unwrap().1;
        let dec = Decoder::new(Cursor::new(bytes)).unwrap();
        let per_ms = dec.sample_rate() as usize * dec.channels() as usize / 1000;
        let s: Vec<f32> = dec.map(f32::from).collect();
        let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let first_ms = |db: f32| {
            let level = peak * 10f32.powf(db / 20.0);
            s.chunks(per_ms * 5)
                .position(|c| {
                    (c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).sqrt() > level
                })
                .map(|k| k * 5)
        };
        assert!(
            first_ms(-20.0).is_some_and(|t| t <= 20),
            "{:?}",
            first_ms(-20.0)
        );
        assert!(
            first_ms(-12.0).is_some_and(|t| t <= 60),
            "{:?}",
            first_ms(-12.0)
        );
    }

    #[test]
    fn every_weapon_has_its_sounds() {
        for (i, d) in WEAPONS.iter().enumerate() {
            let (f, _) = file_of(Sfx::Shot(i));
            assert!(
                f != "shot_glock" || d.name == "Glock-18",
                "{} sans son",
                d.name
            );
            for s in [Sfx::Shot(i), Sfx::Reload(i), Sfx::Draw(i)] {
                let (f, _) = file_of(s);
                let bytes = FILES.iter().find(|x| x.0 == f).unwrap().1;
                assert!(Decoder::new(Cursor::new(bytes)).is_ok(), "{f} illisible");
            }
        }
        // Chaque arme a son propre son de sortie.
        let draws: std::collections::HashSet<&str> = (0..WEAPONS.len())
            .map(|i| file_of(Sfx::Draw(i)).0)
            .collect();
        assert_eq!(draws.len(), WEAPONS.len());
        for s in [
            Sfx::Cycle,
            Sfx::ScopeIn,
            Sfx::ScopeOut,
            Sfx::Dry,
            Sfx::KnifeSwing,
            Sfx::KnifeHit,
            Sfx::Pin,
            Sfx::Throw,
            Sfx::Bounce,
            Sfx::He,
            Sfx::He,
            Sfx::HeFar,
            Sfx::Flash,
            Sfx::Smoke,
            Sfx::Molotov,
            Sfx::Fire,
            Sfx::Decoy,
            Sfx::Draw(0),
            Sfx::DrawKnife,
            Sfx::DrawNade,
            Sfx::ReloadEnd,
            Sfx::Hammer,
            Sfx::BombBeep,
            Sfx::BombBlast,
        ] {
            let (f, _) = file_of(s);
            assert!(FILES.iter().any(|x| x.0 == f));
        }
    }
}
