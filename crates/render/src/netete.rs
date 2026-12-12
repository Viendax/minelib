//! (v506) La netteté de l'image sur la partie graphique intégrée du processeur.
//!
//! « Fais que ça soit un peu moins flou d'un peu plus loin autour de nous, surtout quand il n'y
//! a pas de projecteur » (Viendax, 12 décembre, 19 h 41, sur la partie graphique intégrée).
//! Depuis la v448, l'image du monde y est dessinée plus petite que l'écran (`echelle_integree`,
//! 50 % au départ), puis agrandie : c'est ce qu'il fallait pour tenir 60 images par seconde avec
//! les lumières de sa soirée (`gpu_plan.rs` côté jeu). Sans elles, la carte a de la réserve, et
//! l'image restait aussi floue.
//!
//! Ici, l'échelle monte au-dessus du réglage du joueur, par paliers (`STEPS`), tant que la
//! carte en a les moyens : la pointe de son temps par image des `PEAK_S` dernières secondes,
//! estimée au palier du dessus (au nombre de pixels de l'image du monde : l'estimation est plus
//! chère que la réalité, l'anticrénelage et l'affichage restant à la taille de l'écran), doit
//! tenir dans `UP` de la durée d'une image à 60 images par seconde (`TARGET_MS`). Dès que la
//! carte passe `DOWN` de cette durée pendant `OVER_S`, l'échelle redescend d'un palier (et ne
//! remonte pas avant `DOWN_HOLD`, de plus en plus longtemps si la montée a raté : `HELD`).
//! Jamais sous le réglage du joueur, jamais au-delà de l'écran. Rien ne se mesure sans les
//! horodatages de la carte : alors, le réglage du joueur. Chaque changement d'échelle refait les
//! images de l'anticrénelage (quelques images moins lissées) : d'où les attentes.

/// Multiplicateurs de l'échelle du joueur, du réglage (0) au plus net (100 % au plus).
pub const STEPS: [f32; 5] = [1.0, 1.2, 1.4, 1.7, 2.0];
/// La durée d'une image visée sur cette carte (ms) : 60 images par seconde (v384, v448).
pub const TARGET_MS: f32 = 1000.0 / 60.0;
/// Part de `TARGET_MS` où la pointe estimée au palier du dessus doit tenir pour qu'on y monte.
pub const UP: f32 = 0.7;
/// Au-delà de cette part de `TARGET_MS`, pendant `OVER_S`, on redescend d'un palier.
pub const DOWN: f32 = 0.95;
/// Secondes au moins entre deux changements (les mesures d'après un changement attendent que
/// les images de l'anticrénelage soient refaites et que les horodatages suivent).
pub const DWELL: f64 = 3.0;
/// Secondes de mesures ignorées après un changement.
const SETTLE: f64 = 0.5;
/// Secondes de suite au-delà de `DOWN` avant de redescendre.
pub const OVER_S: f64 = 0.25;
/// Secondes sans monter après une descente.
pub const DOWN_HOLD: f64 = 10.0;
/// Un palier quitté par le bas moins de tant de secondes après y être monté : l'attente avant
/// d'y remonter double (`DOWN_HOLD` × 2, 4, 8, 16 au plus).
pub const HELD: f64 = 30.0;
const MAX_BACKOFF: u8 = 4;
/// La pointe des mesures de tant de secondes (par tranches de `PEAK_SLOT`).
pub const PEAK_S: f64 = 3.0;
const PEAK_SLOT: f64 = 0.5;
const PEAK_SLOTS: usize = 6;

/// L'échelle de rendu au palier `step` pour le réglage du joueur `base` (100 % au plus).
pub fn scale(base: f32, step: usize) -> f32 {
    let k = STEPS[step.min(STEPS.len() - 1)];
    (base * k).min(1.0)
}

/// Le plus haut palier utile pour le réglage `base` : le premier qui atteint 100 %.
pub fn top(base: f32) -> usize {
    (0..STEPS.len())
        .find(|&s| scale(base, s) >= 0.999)
        .unwrap_or(STEPS.len() - 1)
}

/// Essais : `MINELIB_NETTETE=1` l'allume sur toute carte, `0` l'éteint.
pub fn forced() -> Option<bool> {
    static F: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *F.get_or_init(|| match std::env::var("MINELIB_NETTETE").ok()?.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    })
}

/// L'échelle de rendu qui suit la réserve de la carte (voir le module).
#[derive(Debug)]
pub struct Sharpness {
    /// Allumée (la partie graphique intégrée, ou `MINELIB_NETTETE=1`).
    pub on: bool,
    step: usize,
    t0: std::time::Instant,
    changed_at: f64,
    raised_at: f64,
    up_after: f64,
    backoff: u8,
    over_since: Option<f64>,
    slots: [f32; PEAK_SLOTS],
    slot_at: i64,
    measured_since: Option<f64>,
    recent: Option<[f32; 2]>,
}

impl Default for Sharpness {
    fn default() -> Self {
        Self {
            on: false,
            step: 0,
            t0: std::time::Instant::now(),
            changed_at: f64::NEG_INFINITY,
            raised_at: f64::NEG_INFINITY,
            up_after: 0.0,
            backoff: 0,
            over_since: None,
            slots: [0.0; PEAK_SLOTS],
            slot_at: 0,
            measured_since: None,
            recent: None,
        }
    }
}

impl Sharpness {
    /// Allumée (`on`) ou non, au réglage du joueur.
    pub fn new(on: bool) -> Self {
        Self {
            on,
            ..Default::default()
        }
    }

    /// Le palier du moment (0 : le réglage du joueur).
    pub fn step(&self) -> usize {
        if self.on {
            self.step
        } else {
            0
        }
    }

    /// L'échelle de rendu à dessiner pour le réglage du joueur `base`.
    pub fn scale(&self, base: f32) -> f32 {
        scale(base, self.step())
    }

    /// Une mesure : `total`, le temps de la carte pour une image (ms) ; `base`, le réglage du
    /// joueur. Rend une ligne pour le journal quand l'échelle change.
    pub fn measure(&mut self, total: f32, base: f32) -> Option<String> {
        let now = self.t0.elapsed().as_secs_f64();
        self.measure_at(total, base, now)
    }

    pub(crate) fn measure_at(&mut self, total: f32, base: f32, now: f64) -> Option<String> {
        if !self.on || !total.is_finite() || total <= 0.0 {
            return None;
        }
        let top = top(base);
        if self.step > top {
            self.step = top;
        }
        if now - self.changed_at < SETTLE {
            return None;
        }
        // La pointe : des tranches de `PEAK_SLOT`, chacune le plus haut de ses mesures (une
        // image isolée plus longue, d'une seule mesure, ne compte pas : le plus petit de trois
        // de suite).
        let [a, b] = self.recent.unwrap_or([total; 2]);
        self.recent = Some([b, total]);
        let v = total.min(a).min(b);
        let s = (now / PEAK_SLOT).floor() as i64;
        match self.measured_since {
            None => {
                self.slots = [0.0; PEAK_SLOTS];
                self.slot_at = s;
                self.measured_since = Some(now);
            }
            Some(_) => {
                while self.slot_at < s {
                    self.slot_at += 1;
                    self.slots[self.slot_at.rem_euclid(PEAK_SLOTS as i64) as usize] = 0.0;
                }
            }
        }
        let i = s.rem_euclid(PEAK_SLOTS as i64) as usize;
        self.slots[i] = self.slots[i].max(v);
        let peak = self.slots.iter().copied().fold(0.0, f32::max);
        let full = self.measured_since.is_some_and(|t| now - t >= PEAK_S);
        // Trop cher : on redescend d'un palier, sans attendre la pointe.
        self.over_since = match self.over_since {
            Some(t) if total >= DOWN * TARGET_MS => Some(t),
            None if total >= DOWN * TARGET_MS => Some(now),
            _ => None,
        };
        if let Some(t) = self.over_since {
            if self.step > 0 && now - t >= OVER_S {
                let from = scale(base, self.step);
                self.step -= 1;
                if now - self.raised_at < HELD {
                    self.backoff = (self.backoff + 1).min(MAX_BACKOFF);
                } else {
                    self.backoff = 0;
                }
                self.up_after = now + DOWN_HOLD * f64::from(1u32 << self.backoff);
                self.changed(now);
                return Some(format!(
                    "netteté (carte intégrée) : échelle de rendu {:.0} % → {:.0} % (la carte à {total:.1} ms \
                     par image, au-delà de {:.1} ; pas de remontée avant {:.0} s)",
                    from * 100.0,
                    scale(base, self.step) * 100.0,
                    DOWN * TARGET_MS,
                    self.up_after - now,
                ));
            }
        }
        if self.step < top && full && now >= self.up_after && now - self.changed_at >= DWELL {
            let ratio = scale(base, self.step + 1) / scale(base, self.step);
            let guess = peak * ratio * ratio;
            if guess <= UP * TARGET_MS {
                let from = scale(base, self.step);
                self.step += 1;
                self.raised_at = now;
                self.changed(now);
                return Some(format!(
                    "netteté (carte intégrée) : échelle de rendu {:.0} % → {:.0} % (la carte à {peak:.1} ms \
                     par image au plus ces {PEAK_S:.0} dernières secondes, {guess:.1} prévues ; but : \
                     {:.0} images par seconde)",
                    from * 100.0,
                    scale(base, self.step) * 100.0,
                    1000.0 / TARGET_MS,
                ));
            }
        }
        None
    }

    fn changed(&mut self, now: f64) {
        self.changed_at = now;
        self.measured_since = None;
        self.over_since = None;
        self.recent = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une image de `ms` millisecondes toutes les `1/fps` secondes, de `from` à `to` secondes ;
    /// rend les lignes du journal.
    fn run(
        s: &mut Sharpness,
        base: f32,
        from: f64,
        to: f64,
        fps: f64,
        mut ms: impl FnMut(usize) -> f32,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let mut t = from;
        while t < to {
            // Le temps de la carte suit le nombre de pixels de l'image du monde.
            let k = scale(base, s.step()) / base;
            if let Some(l) = s.measure_at(ms(s.step()) * k * k, base, t) {
                out.push(l);
            }
            t += 1.0 / fps;
        }
        out
    }

    /// Les paliers : du réglage du joueur à 100 % au plus, jamais au-delà, jamais en dessous.
    #[test]
    fn the_steps_go_from_the_players_setting_to_the_screen() {
        assert_eq!(scale(0.5, 0), 0.5);
        assert!((scale(0.5, 1) - 0.6).abs() < 1e-6);
        assert!((scale(0.5, 2) - 0.7).abs() < 1e-6);
        assert!((scale(0.5, 3) - 0.85).abs() < 1e-6);
        assert_eq!(scale(0.5, 4), 1.0);
        assert_eq!(top(0.5), 4);
        assert_eq!(top(0.75), 2, "1,4 × 0,75 ≥ 1");
        assert_eq!(top(1.0), 0, "déjà à l'écran : rien à monter");
        assert_eq!(scale(0.75, 4), 1.0);
        // Éteinte : le réglage, quoi qu'on mesure.
        let mut s = Sharpness::default();
        assert!(run(&mut s, 0.5, 0.0, 30.0, 60.0, |_| 2.0).is_empty());
        assert_eq!(s.scale(0.5), 0.5);
    }

    /// Une carte qui a de la réserve (sans projecteur) monte jusqu'à ce que la pointe estimée ne
    /// tienne plus dans `UP` de 60 images par seconde ; avec les lumières (plus chère), elle
    /// redescend aussitôt, et ne remonte pas avant `DOWN_HOLD`.
    #[test]
    fn a_card_with_room_gets_sharper_and_comes_back_with_the_lights() {
        let mut s = Sharpness {
            on: true,
            ..Default::default()
        };
        // 2 ms à 50 % : 8 ms à 100 % (×4) : tout tient (11,7 ms).
        let lines = run(&mut s, 0.5, 0.0, 40.0, 60.0, |_| 2.0);
        assert_eq!(s.step(), top(0.5), "{lines:?}");
        assert_eq!(s.scale(0.5), 1.0);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[0].contains("50 % → 60 %"), "{}", lines[0]);
        // Les projecteurs arrivent : 6 ms à 50 %, 24 à 100 % : redescend palier par palier
        // jusqu'à ce que ça tienne (60 % : 8,6 ms ; 70 % : 11,8 ; 85 % : 17,3).
        let lines = run(&mut s, 0.5, 40.0, 60.0, 60.0, |_| 6.0);
        assert!(lines.iter().all(|l| l.contains("→")), "{lines:?}");
        assert!(s.scale(0.5) <= 0.7 + 1e-6, "{}", s.scale(0.5));
        let held = s.step();
        // Toujours les projecteurs : elle ne remonte pas au palier qui ne tient pas.
        let lines = run(&mut s, 0.5, 60.0, 120.0, 60.0, |_| 6.0);
        assert!(s.step() <= held, "{lines:?}");
        assert!(s.scale(0.5) * s.scale(0.5) * 4.0 * 6.0 <= DOWN * TARGET_MS + 1e-3);
        // Plus de projecteurs : elle remonte (après l'attente).
        run(&mut s, 0.5, 120.0, 200.0, 60.0, |_| 2.0);
        assert_eq!(s.scale(0.5), 1.0);
    }

    /// Une seule image longue (un à-coup) ne fait pas descendre ; une pointe qui revient
    /// empêche de monter au palier qu'elle ne tiendrait pas.
    #[test]
    fn a_single_slow_frame_is_not_a_reason_to_change() {
        let mut s = Sharpness {
            on: true,
            ..Default::default()
        };
        run(&mut s, 0.5, 0.0, 40.0, 60.0, |_| 2.0);
        let step = s.step();
        let mut n = 0usize;
        let lines = run(&mut s, 0.5, 40.0, 60.0, 60.0, |_| {
            n += 1;
            if n.is_multiple_of(120) {
                40.0
            } else {
                2.0
            }
        });
        assert_eq!(s.step(), step, "{lines:?}");
        // Une pointe à 3,3 ms par image toutes les secondes à 50 % : 85 % (×2,89 : 9,5 ms)
        // tient ; 100 % (×4 : 13,2) non.
        let mut s = Sharpness {
            on: true,
            ..Default::default()
        };
        let mut n = 0usize;
        run(&mut s, 0.5, 0.0, 60.0, 60.0, |_| {
            n += 1;
            if (n / 3).is_multiple_of(20) {
                3.3
            } else {
                1.5
            }
        });
        assert!((s.scale(0.5) - 0.85).abs() < 1e-6, "{}", s.scale(0.5));
    }
}
