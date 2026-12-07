//! (v472) La réserve de la carte graphique d'abord pour lisser les rayons de lumière, puis pour
//! les FPS.
//!
//! « Rends ce genre de scène plus lisse avec, et le reste je veux le voir dans mes FPS ; peu
//! importe la carte graphique, ça fait ça dans cet ordre s'il y a plus de perf dispo sur une
//! carte » (Viendax, 7 décembre, sa scène de soirée sur le PC fixe : 144 images par seconde, la
//! carte à moitié). Ses réponses : « plus lisse », ce sont **les rayons de lumière** (calculés
//! sur plus de pixels, avec plus de pas : moins de grain et de traînées quand on bouge) ; « de la
//! perf en plus », c'est **au-delà de la fréquence de l'écran** : ce que la carte peut faire au-
//! delà va au lissage jusqu'à son maximum, puis le reste fait monter les FPS ; pareil sur toute
//! carte, AMD comprise.
//!
//! Les rayons ont des niveaux au-dessus des réglages du joueur (`LEVELS` : plus de pas, puis le
//! tiers et la moitié de l'image au lieu du quart), jamais en dessous. Le temps de la carte par
//! image (horodatages de la carte, `GpuTimes`, lissé sur un quart de seconde) dit où on en est :
//! tant que le niveau suivant tiendrait dans `UP` de la durée d'une image de l'écran, les rayons
//! montent d'un niveau (au plus toutes les `UP_DWELL` secondes) ; dès que la carte passe `DOWN`
//! de cette durée, ils redescendent tout de suite au niveau qui y tient (et ne remontent pas
//! avant `DOWN_HOLD`, de plus en plus longtemps vers un niveau qui coûte plus que prévu :
//! `HELD`). Au plus haut, la carte a fini de lisser : le reste de sa réserve fait les
//! FPS. Une carte qui ne tient pas la fréquence de l'écran avec les réglages du joueur reste
//! sur eux. Rien ne se mesure sans horodatages de la carte : alors, les réglages du joueur.

use crate::lights::DynSettings;
use crate::perf::GpuTimes;

/// Les niveaux au-dessus des réglages du joueur (le niveau 0) : (pixels de l'image par pixel des
/// rayons, de côté ; pas de leur marche). Un niveau ne rend jamais moins que les réglages : la
/// plus petite des deux tailles, le plus grand des deux nombres de pas. Rangés par coût (par
/// rapport à ceux par défaut, au quart de l'image et 16 pas : ×1,5, ×2, ×3,6, ×8, ×12).
pub const LEVELS: [(u32, u32); 5] = [(4, 24), (4, 32), (3, 32), (2, 32), (2, 48)];
/// Le plus haut niveau.
pub const MAX: usize = LEVELS.len();
/// Part de la durée d'une image de l'écran où le niveau suivant doit tenir pour qu'on y monte :
/// de la marge pour les pointes (le 1 % bas).
pub const UP: f32 = 0.85;
/// Au-delà de cette part, la carte ne tient plus la fréquence de l'écran : on redescend.
pub const DOWN: f32 = 0.97;
/// Secondes au moins entre deux montées.
pub const UP_DWELL: f64 = 2.0;
/// Secondes sans monter après une descente (pas d'aller-retour sur une scène à la limite).
pub const DOWN_HOLD: f64 = 10.0;
/// Un niveau quitté par le bas moins de tant de secondes après y être monté : la montée a raté
/// (il coûte plus que prévu sur cette carte et cette scène) ; l'attente avant d'y remonter
/// double à chaque fois (`DOWN_HOLD` × 2, 4, 8, 16 au plus). Tenu autant, il est bon de nouveau.
pub const HELD: f64 = 30.0;
const MAX_BACKOFF: u8 = 4;
/// Après un changement : secondes de mesures ignorées (les horodatages de la carte arrivent
/// quelques images plus tard), puis secondes de mesures avant de décider de nouveau.
const SETTLE: f64 = 0.3;
const WARM: f64 = 0.4;
/// Temps de lissage des mesures (s).
const TAU: f64 = 0.25;
/// En dessous (ms par image), pas de rayons à l'écran : rien à décider.
const ACTIVE_MS: f32 = 0.02;
/// Le bilan du journal, toutes les tant de secondes (s'il y a eu des rayons).
const SUMMARY_S: f64 = 60.0;

/// (pixels de l'image par pixel des rayons, de côté ; pas) au niveau `level`, pour les réglages
/// du joueur `base`.
pub fn at(level: usize, base: (u32, u32)) -> (u32, u32) {
    match level.checked_sub(1).and_then(|i| LEVELS.get(i)) {
        Some(&(k, steps)) => (base.0.min(k), base.1.max(steps)),
        None => base,
    }
}

/// En clair pour le journal : « au quart de l'image, 24 pas ».
pub fn describe((k, steps): (u32, u32)) -> String {
    let part = match k {
        1 => "à l'image entière".to_string(),
        2 => "à la moitié de l'image".to_string(),
        3 => "au tiers de l'image".to_string(),
        4 => "au quart de l'image".to_string(),
        k => format!("au 1/{k} de l'image"),
    };
    format!("{part}, {steps} pas")
}

/// Moyenne qui suit les mesures sur `TAU` secondes.
#[derive(Clone, Copy, Debug, Default)]
struct Ema {
    v: f32,
    set: bool,
}

impl Ema {
    fn add(&mut self, x: f32, dt: f64) {
        if !self.set {
            *self = Ema { v: x, set: true };
            return;
        }
        let a = (1.0 - (-dt.max(0.0) / TAU).exp()) as f32;
        self.v += (x - self.v) * a;
    }
}

/// Le lissage des rayons d'une carte.
#[derive(Clone, Debug)]
pub struct Rays {
    /// Durée d'une image de l'écran (ms) et sa fréquence ; `None` : pas encore dite par le jeu.
    budget: Option<(f32, f32)>,
    level: usize,
    /// Réglages du joueur (pixels de côté, pas), vus à la dernière image.
    base: (u32, u32),
    /// Moyennes (ms par image) : toute l'image, la marche des rayons, leur reprise.
    total: Ema,
    march: Ema,
    resume: Ema,
    last: Option<f64>,
    changed_at: f64,
    down_at: f64,
    /// Le dernier changement était une montée.
    went_up: bool,
    /// Montées ratées de suite vers chaque niveau (voir `HELD`).
    failed: [u8; MAX + 1],
    /// Le bilan en cours : son début, le temps passé à chaque niveau avec des rayons à l'écran,
    /// et la somme du temps de la carte pendant ce temps.
    since: f64,
    per_level: [f64; MAX + 1],
    gpu_sum: f64,
    gpu_n: u32,
    changes: u32,
    t0: std::time::Instant,
}

impl Default for Rays {
    fn default() -> Self {
        Self {
            budget: None,
            level: 0,
            base: (4, 16),
            total: Ema::default(),
            march: Ema::default(),
            resume: Ema::default(),
            last: None,
            // Au lancement comme après un changement : des mesures avant de décider.
            changed_at: 0.0,
            down_at: f64::NEG_INFINITY,
            went_up: false,
            failed: [0; MAX + 1],
            since: 0.0,
            per_level: [0.0; MAX + 1],
            gpu_sum: 0.0,
            gpu_n: 0,
            changes: 0,
            t0: std::time::Instant::now(),
        }
    }
}

impl Rays {
    /// La fréquence de l'écran (images par seconde qu'il montre ; avec la limite d'images du
    /// joueur si elle est plus basse) ; `None` : pas connue, les rayons restent aux réglages.
    pub fn set_rate(&mut self, hz: Option<f32>) {
        self.budget = hz
            .filter(|h| h.is_finite() && *h >= 20.0)
            .map(|h| (1000.0 / h, h));
        if self.budget.is_none() {
            self.level = 0;
        }
    }

    pub fn level(&self) -> usize {
        self.level
    }

    /// Les réglages de l'image : ceux du joueur, avec les rayons du niveau.
    pub fn apply(&mut self, s: &DynSettings) -> DynSettings {
        self.base = (s.vl_scale.clamp(2, 4), s.vl_steps.max(1));
        let mut out = *s;
        if s.volumetric && self.level > 0 {
            let (k, steps) = at(self.level, self.base);
            out.vl_scale = k;
            out.vl_steps = steps;
        }
        out
    }

    /// Le temps de la carte qu'aurait l'image au niveau `to`, d'après celui du niveau d'à présent :
    /// la marche coûte comme ses pixels et ses pas, la reprise comme ses pixels, le reste ne
    /// change pas.
    fn predict(&self, to: usize) -> f32 {
        let (k0, s0) = at(self.level, self.base);
        let (k1, s1) = at(to, self.base);
        let px = (k0 as f32 / k1 as f32).powi(2);
        let steps = s1 as f32 / s0.max(1) as f32;
        let (t, m, r) = (self.total.v, self.march.v, self.resume.v);
        t - m - r + m * px * steps + r * px
    }

    /// Temps de la carte d'une image (`GpuTimes`, avec quelques images de retard), à l'instant
    /// du jeu. Rend la ligne du journal d'un changement de niveau.
    pub fn measure(&mut self, g: &GpuTimes) -> Option<String> {
        let now = self.t0.elapsed().as_secs_f64();
        self.measure_at(g, now)
    }

    pub(crate) fn measure_at(&mut self, g: &GpuTimes, now: f64) -> Option<String> {
        let total = if g.whole_n > 0 {
            g.whole / g.whole_n as f32
        } else if g.span > 0.0 {
            g.span
        } else {
            g.total()
        };
        let dt = self.last.map_or(0.0, |l| (now - l).clamp(0.0, 0.25));
        self.last = Some(now);
        // Le bilan : le temps passé à chaque niveau avec des rayons à l'écran.
        if g.volumetric >= ACTIVE_MS {
            self.per_level[self.level] += dt;
            self.gpu_sum += total as f64;
            self.gpu_n += 1;
        }
        let (budget, hz) = self.budget?;
        // Les images d'avant le changement : pas comptées.
        if now - self.changed_at < SETTLE {
            return None;
        }
        self.total.add(total, dt);
        self.march.add(g.volumetric, dt);
        self.resume.add(g.vl_resume, dt);
        if now - self.changed_at < SETTLE + WARM || self.march.v < ACTIVE_MS {
            return None;
        }
        if now - self.changed_at >= HELD {
            self.failed[self.level] = 0;
        }
        let (up, down) = (UP * budget, DOWN * budget);
        if self.level > 0 && self.total.v >= down {
            if self.went_up && now - self.changed_at < HELD {
                let f = &mut self.failed[self.level];
                *f = (*f + 1).min(MAX_BACKOFF);
            }
            let to = (0..self.level)
                .rev()
                .find(|&l| self.predict(l) <= up)
                .unwrap_or(0);
            return Some(self.change(to, now, budget, hz));
        }
        if self.level < MAX
            && now - self.changed_at >= UP_DWELL
            && now - self.down_at >= DOWN_HOLD * f64::from(1u32 << self.failed[self.level + 1])
            && self.predict(self.level + 1) <= up
        {
            return Some(self.change(self.level + 1, now, budget, hz));
        }
        None
    }

    fn change(&mut self, to: usize, now: f64, budget: f32, hz: f32) -> String {
        let (from, measured, predicted) = (self.level, self.total.v, self.predict(to));
        self.level = to;
        self.changed_at = now;
        self.went_up = to > from;
        if to < from {
            self.down_at = now;
        }
        self.total = Ema::default();
        self.march = Ema::default();
        self.resume = Ema::default();
        self.changes += 1;
        format!(
            "lissage des rayons : niveau {to} sur {MAX} ({}) — la carte {} : {measured:.2} ms par \
             image au niveau {from}, {predicted:.2} prévues, pour {budget:.2} ms par image de \
             l'écran ({hz:.0} Hz)",
            describe(at(to, self.base)),
            if to > from {
                "a de la réserve"
            } else {
                "ne tient plus l'écran"
            },
        )
    }

    /// Le bilan du journal, une fois par minute, s'il y a eu des rayons à l'écran.
    pub fn summary(&mut self) -> Option<String> {
        let now = self.t0.elapsed().as_secs_f64();
        self.summary_at(now)
    }

    pub(crate) fn summary_at(&mut self, now: f64) -> Option<String> {
        if now - self.since < SUMMARY_S {
            return None;
        }
        let span = now - self.since;
        let shown: f64 = self.per_level.iter().sum();
        let out = (shown > 0.0 && self.gpu_n > 0).then(|| {
            let mut parts = Vec::new();
            for l in (0..=MAX).rev() {
                let t = self.per_level[l];
                if t > 0.0 {
                    parts.push(format!(
                        "niveau {l} ({}) {:.0} %",
                        describe(at(l, self.base)),
                        100.0 * t / shown
                    ));
                }
            }
            let screen = self.budget.map_or(
                "fréquence de l'écran pas encore dite".to_string(),
                |(b, hz)| format!("pour {b:.2} ms par image de l'écran ({hz:.0} Hz)"),
            );
            format!(
                "lissage des rayons ({span:.0} s, des rayons à l'écran {:.0} % du temps, {} \
                 changement(s)) : {} ; la carte à {:.2} ms par image en moyenne, {screen}",
                100.0 * shown / span.max(1e-6),
                self.changes,
                parts.join(", "),
                self.gpu_sum / self.gpu_n as f64,
            )
        });
        self.since = now;
        self.per_level = [0.0; MAX + 1];
        self.gpu_sum = 0.0;
        self.gpu_n = 0;
        self.changes = 0;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une carte faite comme celle du PC fixe sur sa scène de soirée (7 décembre, v470, 144 Hz) :
    /// 3,28 ms par image, dont la marche des rayons 0,89 ms et leur reprise 0,23 ms, au quart de
    /// l'image et 16 pas. `scale` : la carte plus lente (×) ou plus rapide (÷).
    fn card(k: u32, steps: u32, scale: f32) -> GpuTimes {
        let px = (4.0 / k as f32).powi(2);
        let march = 0.89 * px * steps as f32 / 16.0 * scale;
        let resume = 0.23 * px * scale;
        let other = (3.28 - 0.89 - 0.23) * scale;
        GpuTimes {
            volumetric: march,
            vl_resume: resume,
            whole: other + march + resume,
            whole_n: 1,
            ..GpuTimes::default()
        }
    }

    /// `seconds` d'images à `fps`, la carte faite par `gpu` (réglages de l'image → temps) :
    /// les niveaux pris (à chaque image) et les lignes du journal.
    fn run(
        r: &mut Rays,
        from: f64,
        seconds: f64,
        fps: f64,
        gpu: &dyn Fn(&DynSettings) -> GpuTimes,
    ) -> (Vec<usize>, Vec<String>) {
        let base = DynSettings {
            vl_scale: 4,
            vl_steps: 16,
            volumetric: true,
            ..DynSettings::default()
        };
        let (mut levels, mut logs) = (Vec::new(), Vec::new());
        let n = (seconds * fps) as usize;
        for i in 0..n {
            let st = r.apply(&base);
            if let Some(l) = r.measure_at(&gpu(&st), from + i as f64 / fps) {
                logs.push(l);
            }
            levels.push(r.level());
        }
        (levels, logs)
    }

    /// Les niveaux : jamais moins que les réglages du joueur ; plus de pas, puis le tiers et la
    /// moitié de l'image ; rangés par coût.
    #[test]
    fn the_levels_never_go_below_the_players_settings() {
        assert_eq!(at(0, (4, 16)), (4, 16));
        assert_eq!(at(1, (4, 16)), (4, 24));
        assert_eq!(at(3, (4, 16)), (3, 32));
        assert_eq!(at(MAX, (4, 16)), (2, 48));
        // Ses réglages à la moitié de l'image et 64 pas : rien de moins.
        for l in 0..=MAX {
            let (k, s) = at(l, (2, 64));
            assert!(k <= 2 && s >= 64, "{l}");
        }
        let cost = |(k, s): (u32, u32)| s as f32 / (k * k) as f32;
        for l in 1..=MAX {
            assert!(cost(at(l, (4, 16))) > cost(at(l - 1, (4, 16))), "{l}");
        }
        assert_eq!(describe((3, 32)), "au tiers de l'image, 32 pas");
        // Les réglages de l'image : seulement les rayons, et seulement s'il y en a.
        let mut r = Rays {
            level: 4,
            ..Rays::default()
        };
        let base = DynSettings {
            vl_scale: 4,
            vl_steps: 16,
            volumetric: true,
            ..DynSettings::default()
        };
        let s = r.apply(&base);
        assert_eq!((s.vl_scale, s.vl_steps), (2, 32));
        assert_eq!(
            DynSettings {
                vl_scale: 4,
                vl_steps: 16,
                ..s
            },
            base
        );
        let off = DynSettings {
            volumetric: false,
            ..base
        };
        assert_eq!(r.apply(&off), off);
    }

    /// Sa scène sur le PC fixe, écran à 144 Hz : les rayons montent jusqu'au tiers de l'image et
    /// 32 pas (5,7 ms par image, sous les 85 % des 6,9 ms d'une image de l'écran) et s'y tiennent
    /// (la moitié de l'image en ferait 10). Sur une carte deux fois plus rapide, jusqu'en haut :
    /// le reste va aux FPS. Sur une carte trop lente pour l'écran (la partie intégrée), rien ne
    /// monte.
    #[test]
    fn the_rays_rise_while_the_card_holds_the_screen_and_stay_there() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (levels, logs) = run(&mut r, 0.0, 30.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(r.level(), 3, "{logs:#?}");
        assert_eq!(logs.len(), 3, "{logs:#?}");
        // Pas plus vite qu'un niveau toutes les 2 s.
        let first = levels.iter().position(|&l| l == 1).unwrap();
        let third = levels.iter().position(|&l| l == 3).unwrap();
        assert!(
            (third - first) as f64 >= 2.0 * UP_DWELL * 144.0 - 2.0,
            "{first} {third}"
        );
        assert!(
            logs[2].contains("niveau 3 sur 5 (au tiers de l'image, 32 pas)"),
            "{}",
            logs[2]
        );
        assert!(logs[2].contains("(144 Hz)"), "{}", logs[2]);
        // Une carte deux fois plus rapide : tout en haut.
        let mut fast = Rays::default();
        fast.set_rate(Some(144.0));
        run(&mut fast, 0.0, 30.0, 300.0, &|s| {
            card(s.vl_scale, s.vl_steps, 0.4)
        });
        assert_eq!(fast.level(), MAX);
        // La partie intégrée (×8) : rien ne monte, rien ne descend sous les réglages.
        let mut slow = Rays::default();
        slow.set_rate(Some(144.0));
        let (levels, logs) = run(&mut slow, 0.0, 30.0, 35.0, &|s| {
            card(s.vl_scale, s.vl_steps, 8.0)
        });
        assert!(
            levels.iter().all(|&l| l == 0) && logs.is_empty(),
            "{logs:?}"
        );
        // Sans fréquence de l'écran dite : rien.
        let mut blind = Rays::default();
        run(&mut blind, 0.0, 30.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(blind.level(), 0);
        // Pas de rayons à l'écran : rien ne monte.
        let mut dark = Rays::default();
        dark.set_rate(Some(144.0));
        run(&mut dark, 0.0, 30.0, 144.0, &|s| GpuTimes {
            volumetric: 0.0,
            vl_resume: 0.0,
            ..card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(dark.level(), 0);
    }

    /// La scène devient plus lourde (plus de faisceaux, la carte qui chauffe) : les rayons
    /// redescendent tout de suite, et en moins de 2 s ils sont au niveau qui tient l'écran (ici
    /// les réglages du joueur) ; ils n'en remontent pas ; sur une scène tout juste à la limite
    /// (mesures bruitées), pas d'aller-retour.
    #[test]
    fn the_rays_come_down_at_once_when_the_card_no_longer_holds_the_screen() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        run(&mut r, 0.0, 30.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(r.level(), 3);
        // Deux fois plus de travail.
        let (levels, logs) = run(&mut r, 30.0, 12.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 2.0)
        });
        let first = levels.iter().position(|&l| l < 3).unwrap();
        assert!(first < (0.1 * 144.0) as usize, "{first}");
        assert!(logs[0].contains("ne tient plus l'écran"), "{}", logs[0]);
        let settled = (2.0 * 144.0) as usize;
        let low = levels[settled];
        let st = at(low, (4, 16));
        assert!(
            card(st.0, st.1, 2.0).whole < DOWN * 1000.0 / 144.0,
            "{low} {logs:#?}"
        );
        assert!(levels[settled..].iter().all(|&l| l == low), "{logs:#?}");
        // Au bord : la carte qui oscille de ±8 % autour de ce qui tient tout juste le niveau 3 :
        // peu de changements en une minute.
        let mut edge = Rays::default();
        edge.set_rate(Some(144.0));
        let k = std::cell::Cell::new(0u32);
        let (_, logs) = run(&mut edge, 0.0, 60.0, 144.0, &|s| {
            k.set(k.get().wrapping_mul(1_103_515_245).wrapping_add(12_345));
            let noise = 1.0 + 0.08 * ((k.get() >> 16) as f32 / 32_768.0 - 1.0);
            card(s.vl_scale, s.vl_steps, 1.03 * noise)
        });
        assert!(logs.len() <= 6, "{logs:#?}");
    }

    /// Une carte où les rayons coûtent plus que prévu à partir du tiers de l'image (×1,6) : le
    /// niveau 3 ne tient pas l'écran. Chaque essai rate, et l'attente avant le suivant double :
    /// trois essais au plus en deux minutes, chacun redescendu en moins de 2 s.
    #[test]
    fn a_level_that_costs_more_than_foreseen_is_tried_less_and_less() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let heavier = |s: &DynSettings| {
            let mut g = card(s.vl_scale, s.vl_steps, 1.0);
            if s.vl_scale <= 3 {
                g.whole += 0.6 * (g.volumetric + g.vl_resume);
                g.volumetric *= 1.6;
                g.vl_resume *= 1.6;
            }
            g
        };
        let (levels, logs) = run(&mut r, 0.0, 120.0, 144.0, &heavier);
        let tries = levels.windows(2).filter(|w| w[0] == 2 && w[1] == 3).count();
        assert!((1..=3).contains(&tries), "{tries} {logs:#?}");
        // Jamais plus de 2 s de suite au niveau 3.
        let mut run3 = 0usize;
        for &l in &levels {
            run3 = if l == 3 { run3 + 1 } else { 0 };
            assert!(run3 < 2 * 144, "{logs:#?}");
        }
        assert_eq!(r.level(), 2);
    }

    /// Le bilan du journal : une fois par minute, le temps à chaque niveau avec des rayons à
    /// l'écran et le temps de la carte ; rien sans rayons.
    #[test]
    fn the_log_says_each_minute_how_smooth_the_rays_were() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        run(&mut r, 0.0, 30.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(r.summary_at(30.0), None);
        run(&mut r, 30.0, 31.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        let line = r.summary_at(61.0).unwrap();
        assert!(line.starts_with("lissage des rayons (61 s, des rayons à l'écran 100 % du temps, 3 changement(s)) : niveau 3 (au tiers de l'image, 32 pas)"), "{line}");
        assert!(
            line.contains("pour 6.94 ms par image de l'écran (144 Hz)"),
            "{line}"
        );
        // Une minute sans rayons : rien.
        run(&mut r, 61.0, 61.0, 144.0, &|s| GpuTimes {
            volumetric: 0.0,
            ..card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(r.summary_at(122.0), None);
    }
}
