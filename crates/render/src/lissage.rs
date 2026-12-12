//! (v472) La réserve de la carte graphique d'abord pour lisser les rayons de lumière, puis pour
//! les FPS. (v496) Et, quand la carte ne tient pas l'écran, l'économie des lumières.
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
//! tiers et la moitié de l'image au lieu du quart). Le temps de la carte par image (horodatages
//! de la carte, `GpuTimes`, lissé sur un quart de seconde) dit où on en est : tant que le niveau
//! suivant tiendrait dans `UP` de la durée d'une image de l'écran, les rayons montent d'un
//! niveau ; dès que la carte passe `DOWN` de cette durée, ils redescendent tout de suite au
//! niveau qui y tient (et ne remontent pas avant `DOWN_HOLD`, de plus en plus longtemps vers un
//! niveau qui coûte plus que prévu : `HELD`). Au plus haut, la carte a fini de lisser : le reste
//! de sa réserve fait les FPS. Rien ne se mesure sans horodatages de la carte : alors, les
//! réglages du joueur.
//!
//! (v496) « Ton travail sur le lissage des lumières, c'est très bien ; juste, il mange un peu
//! plus que le 144 Hz des fois sur mon PC portable » (Viendax, 12 décembre). Son journal du
//! 11 décembre (portable, RTX 4050, 144 Hz) : en soirée, la charge de la carte bat avec la
//! musique (les lyres s'ouvrent et se ferment au son) ; les rayons montaient sur une mesure prise
//! dans un creux (« 2,77 ms au niveau 2, 3,38 prévues ») et la pointe suivante passait l'écran
//! (« 7,77 ms au niveau 3 ») : une vingtaine d'allers-retours en dix minutes, chacun sous les
//! 144 images par seconde le temps de redescendre. Désormais un niveau n'est pris que si **la
//! pointe** des `PEAK_S` dernières secondes y tiendrait (pas la moyenne du moment), et la
//! descente n'attend plus la moyenne : `OVER_S` de suite au-delà d'une image de l'écran suffit.
//!
//! (v496) « Tu peux dégrader uniformément le rendu des ombres et du verre pour gratter des FPS
//! sans trop abîmer le rendu […] quand on n'est pas au FPS max de l'écran » ; « à la vitesse de
//! l'écran quoi qu'il arrive, en réduisant les ombres des blocs colorés uniformément en premier
//! […] et surtout dégrader leurs effets quand c'est à travers les blocs de verre coloré (et
//! d'autant plus quand la scène est tellement exposée qu'on ne les voit même pas) […] j'ai assez
//! de perf pour les ombres classiques, et à travers les blocs ça peut être moins parfait »
//! (Viendax, 12 décembre). Sous les réglages du joueur, des **crans d'économie** (`ECO_MAX`,
//! `eco_describe`, `dl_eco` de dynlights.wgsl), pris seulement quand la carte ne tient pas
//! l'écran aux réglages, sur toute l'image à la fois, dans cet ordre : la couleur du verre par
//! sa carte de teinte (sans suivre le chemin bloc par bloc) pour les lumières qui apportent peu
//! là où elles tombent, puis pour toutes, et les rayons aux trois quarts de leurs pas ; ensuite
//! seulement le bord exact des ombres (pour les lumières faibles, puis toutes), les rayons à
//! la moitié de leurs pas, et l'ombre des lumières faibles en une lecture. Ce que rend chaque
//! cran sur cette carte et cette scène est mesuré quand il est pris (`gain`) : on n'en prend pas
//! plus qu'il n'en faut, et on les rend dès que la pointe tiendrait sans eux.
//!
//! (v512) « En tout cas, proche de moi ça doit être mieux » (Viendax, 12 décembre) : à moins de
//! [`near_radius`] blocs de l'œil, les crans ne prennent rien (sauf le verre des lumières
//! faibles, cran 1) ; les deux derniers crans (6 et 7) rapprochent seulement cette limite, de 8
//! à 5 puis 3 blocs, quand la carte ne tient toujours pas l'écran.

use crate::lights::DynSettings;
use crate::perf::GpuTimes;

/// Les niveaux au-dessus des réglages du joueur (le niveau 0) : (pixels de l'image par pixel des
/// rayons, de côté ; pas de leur marche). Un niveau ne rend jamais moins que les réglages : la
/// plus petite des deux tailles, le plus grand des deux nombres de pas. Rangés par coût (par
/// rapport à ceux par défaut, au quart de l'image et 16 pas : ×1,5, ×2, ×3,6, ×8, ×12).
pub const LEVELS: [(u32, u32); 5] = [(4, 24), (4, 32), (3, 32), (2, 32), (2, 48)];
/// Le plus haut niveau.
pub const MAX: usize = LEVELS.len();
/// (v496) Le dernier cran d'économie sous les réglages du joueur (voir `eco_describe`). (v512)
/// 7 : les crans 6 et 7 rapprochent de l'œil la limite du rendu au mieux (`near_radius`).
pub const ECO_MAX: usize = 7;

/// (v512) Jusqu'à combien de blocs de l'œil la lumière est rendue au mieux, quel que soit le cran
/// (`dl_close` de dynlights.wgsl) : 8 blocs, puis 5 au cran 6 et 3 au cran 7 (le sol à tes
/// pieds : ce qui est plus près est sous l'image quand on regarde devant soi). La limite est
/// tramée sur [`NEAR_BAND`] blocs (l'anticrénelage la fond).
pub fn near_radius(eco: usize) -> f32 {
    match eco {
        0..=5 => 8.0,
        6 => 5.0,
        _ => 3.0,
    }
}

/// (v512) Largeur (blocs) de la bande tramée autour de `near_radius`.
pub const NEAR_BAND: f32 = 3.0;
/// Les barreaux de l'échelle entière : les crans d'économie, les réglages, les niveaux.
const RUNGS: usize = ECO_MAX + 1 + MAX;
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
/// (v496) On ne monte que si la pointe des mesures de tant de secondes tiendrait au barreau du
/// dessus (par tranches de `PEAK_SLOT`).
pub const PEAK_S: f64 = 3.0;
const PEAK_SLOT: f64 = 0.5;
const PEAK_SLOTS: usize = 6;
/// (v496) Tant de secondes de suite au-delà de la durée d'une image de l'écran (chaque image,
/// pas leur moyenne) : la carte ne tient plus l'écran, sans attendre que la moyenne le dise.
pub const OVER_S: f64 = 0.06;
/// En dessous (ms par image), pas de rayons à l'écran : rien à décider.
const ACTIVE_MS: f32 = 0.02;
/// (v496) En dessous (ms par image, toutes les passes des lumières), l'économie ne rendrait
/// rien : pas prise.
const ECO_ACTIVE_MS: f32 = 0.3;
/// (v496) Ce que rend un cran d'économie tant qu'il n'a pas été mesuré ici : le temps des
/// lumières d'avant sur celui d'après.
const ECO_GUESS: f32 = 1.15;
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

/// (v496) Les pas des rayons au cran d'économie `eco`, pour ceux du joueur : entiers jusqu'au
/// cran 1, les trois quarts aux crans 2 et 3, la moitié ensuite ; jamais moins de 8 (ni plus
/// que ceux du joueur).
pub fn eco_steps(eco: usize, steps: u32) -> u32 {
    let part = match eco {
        0 | 1 => return steps,
        2 | 3 => 0.75,
        _ => 0.5,
    };
    ((steps as f32 * part).round() as u32).clamp(8.min(steps), steps)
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

/// (v496) En clair pour le journal : ce que fait le cran d'économie `eco` (avec ceux d'avant).
pub fn eco_describe(eco: usize, steps: u32) -> String {
    let rays = eco_steps(eco, steps);
    match eco {
        0 => "aucune".to_string(),
        1 => "le verre par sa carte pour les lumières faibles".to_string(),
        2 => format!("le verre par sa carte, rayons à {rays} pas"),
        3 => format!(
            "le verre par sa carte, rayons à {rays} pas, bords des ombres par leur carte pour les \
             lumières faibles"
        ),
        4 => format!("le verre et les bords des ombres par leur carte, rayons à {rays} pas"),
        5 => format!(
            "le verre et les bords des ombres par leur carte, rayons à {rays} pas, ombres des \
             lumières faibles en une lecture"
        ),
        _ => format!(
            "le verre et les bords des ombres par leur carte, rayons à {rays} pas, ombres des \
             lumières faibles en une lecture, au mieux seulement à {} blocs de toi",
            near_radius(eco)
        ),
    }
}

/// (v496) Essais : `MINELIB_ECONOMIE=0` à `5` ((v512) à `7`) impose un cran d'économie (sans
/// rien mesurer).
fn forced_eco() -> Option<usize> {
    static F: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *F.get_or_init(|| {
        let v: usize = std::env::var("MINELIB_ECONOMIE")
            .ok()?
            .trim()
            .parse()
            .ok()?;
        Some(v.min(ECO_MAX))
    })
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

/// (v496) La pointe des mesures lissées des `PEAK_S` dernières secondes.
#[derive(Clone, Copy, Debug, Default)]
struct Peak {
    slots: [f32; PEAK_SLOTS],
    at: i64,
    /// La première mesure (depuis le dernier changement) ; `None` : aucune encore.
    since: Option<f64>,
}

impl Peak {
    fn add(&mut self, now: f64, v: f32) {
        let s = (now / PEAK_SLOT).floor() as i64;
        if self.since.is_none() {
            *self = Peak {
                slots: [0.0; PEAK_SLOTS],
                at: s,
                since: Some(now),
            };
        }
        if s != self.at {
            // Les tranches passées depuis : vidées.
            for k in 1..=(s - self.at).clamp(1, PEAK_SLOTS as i64) {
                self.slots[(self.at + k).rem_euclid(PEAK_SLOTS as i64) as usize] = 0.0;
            }
            self.at = s;
        }
        let i = s.rem_euclid(PEAK_SLOTS as i64) as usize;
        self.slots[i] = self.slots[i].max(v);
    }

    fn max(&self) -> f32 {
        self.slots.iter().copied().fold(0.0, f32::max)
    }

    /// `PEAK_S` secondes de mesures depuis le dernier changement ?
    fn full(&self, now: f64) -> bool {
        self.since.is_some_and(|s| now - s >= PEAK_S)
    }
}

/// Le lissage des rayons d'une carte, et (v496) l'économie de ses lumières.
#[derive(Clone, Debug)]
pub struct Rays {
    /// Durée d'une image de l'écran (ms) et sa fréquence ; `None` : pas encore dite par le jeu.
    budget: Option<(f32, f32)>,
    level: usize,
    /// (v496) Le cran d'économie sous les réglages (0 : aucun) ; jamais avec un niveau.
    eco: usize,
    /// Réglages du joueur (pixels de côté, pas), vus à la dernière image.
    base: (u32, u32),
    /// Moyennes (ms par image) : toute l'image, la marche des rayons, leur reprise, et (v496)
    /// toutes les passes des lumières (ce que l'économie allège).
    total: Ema,
    march: Ema,
    resume: Ema,
    lit: Ema,
    /// (v496) La pointe du temps de la carte depuis le dernier changement (de chaque image, pas
    /// de leur moyenne : un temps fort de la musique dure un dixième de seconde ; la plus
    /// petite de trois images de suite, `recent` : une image bloquée seule n'est pas une
    /// charge), et depuis quand chaque image passe la durée d'une image de l'écran (avec la
    /// somme et le nombre de ces images).
    peak: Peak,
    recent: Option<[f32; 2]>,
    over: Option<(f64, f32, u32)>,
    last: Option<f64>,
    changed_at: f64,
    down_at: f64,
    /// Le dernier changement était une montée.
    went_up: bool,
    /// Montées ratées de suite vers chaque barreau (voir `HELD`).
    failed: [u8; RUNGS],
    /// (v496) Ce que rend chaque cran d'économie ici (le temps des lumières d'avant sur celui
    /// d'après ; `None` : pas encore mesuré, `ECO_GUESS`), et celui qui vient d'être pris, à
    /// mesurer : (premier cran, dernier, le temps des lumières d'avant).
    gain: [Option<f32>; ECO_MAX + 1],
    taken: Option<(usize, usize, f32)>,
    /// Le bilan en cours : son début, le temps passé à chaque barreau avec des rayons à l'écran
    /// (ou de l'économie), et la somme du temps de la carte pendant ce temps.
    since: f64,
    per_level: [f64; RUNGS],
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
            eco: 0,
            base: (4, 16),
            total: Ema::default(),
            march: Ema::default(),
            resume: Ema::default(),
            lit: Ema::default(),
            peak: Peak::default(),
            recent: None,
            over: None,
            last: None,
            // Au lancement comme après un changement : des mesures avant de décider.
            changed_at: 0.0,
            down_at: f64::NEG_INFINITY,
            went_up: false,
            failed: [0; RUNGS],
            gain: [None; ECO_MAX + 1],
            taken: None,
            since: 0.0,
            per_level: [0.0; RUNGS],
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
            self.eco = 0;
        }
    }

    pub fn level(&self) -> usize {
        self.level
    }

    /// (v496) Le cran d'économie des lumières (0 : aucun).
    pub fn eco(&self) -> usize {
        forced_eco().unwrap_or(self.eco)
    }

    /// Le barreau de l'échelle entière : `ECO_MAX` aux réglages du joueur.
    fn rung(&self) -> usize {
        ECO_MAX + self.level - self.eco
    }

    /// Les réglages de l'image : ceux du joueur, avec les rayons du niveau, ou (v496) le cran
    /// d'économie.
    pub fn apply(&mut self, s: &DynSettings) -> DynSettings {
        self.base = (s.vl_scale.clamp(2, 4), s.vl_steps.max(1));
        let mut out = *s;
        if s.volumetric && self.level > 0 {
            let (k, steps) = at(self.level, self.base);
            out.vl_scale = k;
            out.vl_steps = steps;
        }
        let eco = self.eco();
        if eco > 0 {
            out.economy = eco as u8;
            out.vl_steps = eco_steps(eco, s.vl_steps.max(1));
        }
        out
    }

    /// Le temps de la carte qu'aurait l'image au niveau `to`, d'après celui du niveau d'à présent
    /// (`t` ms par image, la moyenne ou la pointe) : la marche coûte comme ses pixels et ses
    /// pas, la reprise comme ses pixels, le reste ne change pas.
    fn predict(&self, to: usize, t: f32) -> f32 {
        let (k0, s0) = at(self.level, self.base);
        let (k1, s1) = at(to, self.base);
        let px = (k0 as f32 / k1 as f32).powi(2);
        let steps = s1 as f32 / s0.max(1) as f32;
        // (La marche et la reprise prennent la même part de la pointe que de la moyenne.)
        let f = t / self.total.v.max(1e-3);
        let (m, r) = (self.march.v * f, self.resume.v * f);
        t - m - r + m * px * steps + r * px
    }

    /// (v496) Le temps de la carte qu'aurait l'image au cran d'économie `to`, d'après celui du
    /// cran d'à présent (`t` ms par image) : seules les passes des lumières changent, de ce que
    /// rend chaque cran (`gain`).
    fn predict_eco(&self, to: usize, t: f32) -> f32 {
        let f = t / self.total.v.max(1e-3);
        let lit = (self.lit.v * f).min(t);
        let mut k = 1.0;
        for e in self.eco.min(to) + 1..=self.eco.max(to) {
            k *= self.gain[e].unwrap_or(ECO_GUESS);
        }
        if to > self.eco {
            t - lit + lit / k
        } else {
            t - lit + lit * k
        }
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
        // (v496) Les passes des lumières : ce que l'économie allège.
        // (v512) Les miroirs : les reflets directs et les reflets de reflets.
        let lit = g.lights + g.lights_half + g.water + g.mirror + g.mirror_deep + g.volumetric;
        let dt = self.last.map_or(0.0, |l| (now - l).clamp(0.0, 0.25));
        self.last = Some(now);
        // Le bilan : le temps passé à chaque barreau avec des rayons à l'écran (ou de
        // l'économie).
        if g.volumetric >= ACTIVE_MS || self.eco > 0 {
            self.per_level[self.rung()] += dt;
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
        self.lit.add(lit, dt);
        let [a, b] = self.recent.unwrap_or([total; 2]);
        self.peak.add(now, total.min(a).min(b));
        self.recent = Some([b, total]);
        // (v496) Chaque image au-delà de la durée d'une image de l'écran, de suite.
        self.over = match self.over {
            Some((t, sum, n)) if total >= budget => Some((t, sum + total, n + 1)),
            None if total >= budget => Some((now, total, 1)),
            _ => None,
        };
        if now - self.changed_at < SETTLE + WARM {
            return None;
        }
        // (v496) Ce qu'a rendu le cran d'économie qui vient d'être pris : mesuré une fois, sur
        // les premières mesures d'après (la scène n'a guère eu le temps de changer).
        if let Some((first, last, before)) = self.taken.take() {
            if before >= ECO_ACTIVE_MS && self.lit.v > 0.01 {
                // Plusieurs crans d'un coup : chacun garde sa part de ce qu'ils rendaient
                // ensemble.
                let n = (last + 1 - first) as f32;
                let known: f32 = (first..=last)
                    .map(|e| self.gain[e].unwrap_or(ECO_GUESS))
                    .product();
                let k = ((before / self.lit.v) / known).powf(1.0 / n);
                for e in first..=last {
                    let g = self.gain[e].unwrap_or(ECO_GUESS) * k;
                    self.gain[e] = Some(g.clamp(1.0, 4.0));
                }
                return Some(format!(
                    "économie des lumières : {} {:.2} ms par image ici (les lumières : \
                     {before:.2} ms avant, {:.2} après)",
                    if first == last {
                        format!("le cran {last} rend")
                    } else {
                        format!("les crans {first} à {last} rendent")
                    },
                    before - self.lit.v,
                    self.lit.v
                ));
            }
        }
        if now - self.changed_at >= HELD {
            self.failed[self.rung()] = 0;
        }
        let (up, down) = (UP * budget, DOWN * budget);
        // La charge du moment : la moyenne, ou les images de suite au-delà de l'écran.
        let over = self
            .over
            .filter(|&(t, _, n)| now - t >= OVER_S && n >= 3)
            .map(|(_, sum, n)| sum / n as f32);
        let load = over.map_or(self.total.v, |o| o.max(self.total.v));
        let hot = self.total.v >= down || over.is_some();
        let rays = self.march.v >= ACTIVE_MS;
        let lit = self.lit.v >= ECO_ACTIVE_MS;
        if hot && self.level > 0 && (rays || lit) {
            self.note_failed(now);
            let to = (0..self.level)
                .rev()
                .find(|&l| self.predict(l, load) <= up)
                .unwrap_or(0);
            return Some(self.change(to, now, budget, hz, load));
        }
        if hot && self.level == 0 && self.eco < ECO_MAX && lit {
            self.note_failed(now);
            // Pas plus de crans qu'il n'en faut : le premier qui tiendrait l'écran (`down` : comme
            // pour y rester), d'après ce que chacun a rendu ici ; un cran jamais mesuré est pris
            // seul, pour le mesurer.
            let to = (self.eco + 1..=ECO_MAX)
                .find(|&e| self.gain[e].is_none() || self.predict_eco(e, load) <= down)
                .unwrap_or(ECO_MAX);
            return Some(self.change_eco(to, now, budget, hz, load));
        }
        // Monter : jamais sur une mesure prise dans un creux (voir `PEAK_S`).
        let waited = |rung: usize| {
            now - self.changed_at >= UP_DWELL
                && self.peak.full(now)
                && now - self.down_at >= DOWN_HOLD * f64::from(1u32 << self.failed[rung])
        };
        let peak = self.peak.max();
        if self.eco > 0 {
            if waited(self.rung() + 1) && self.predict_eco(self.eco - 1, peak) <= up {
                return Some(self.change_eco(self.eco - 1, now, budget, hz, peak));
            }
            return None;
        }
        if rays
            && self.level < MAX
            && waited(self.rung() + 1)
            && self.predict(self.level + 1, peak) <= up
        {
            return Some(self.change(self.level + 1, now, budget, hz, peak));
        }
        None
    }

    /// Un barreau quitté par le bas peu après y être monté : la montée a raté (voir `HELD`).
    fn note_failed(&mut self, now: f64) {
        if self.went_up && now - self.changed_at < HELD {
            let f = &mut self.failed[self.rung()];
            *f = (*f + 1).min(MAX_BACKOFF);
        }
    }

    fn reset(&mut self, now: f64, up: bool) {
        self.changed_at = now;
        self.went_up = up;
        if !up {
            self.down_at = now;
        }
        self.total = Ema::default();
        self.march = Ema::default();
        self.resume = Ema::default();
        self.lit = Ema::default();
        self.peak = Peak::default();
        self.recent = None;
        self.over = None;
        self.changes += 1;
    }

    /// `measured` : la charge sur laquelle la décision est prise (la moyenne ou les images de
    /// suite au-delà de l'écran pour descendre, la pointe pour monter).
    fn change(&mut self, to: usize, now: f64, budget: f32, hz: f32, measured: f32) -> String {
        let (from, predicted) = (self.level, self.predict(to, measured));
        self.level = to;
        self.reset(now, to > from);
        format!(
            "lissage des rayons : niveau {to} sur {MAX} ({}) — la carte {} : {measured:.2} ms par \
             image au niveau {from}{}, {predicted:.2} prévues, pour {budget:.2} ms par image de \
             l'écran ({hz:.0} Hz)",
            describe(at(to, self.base)),
            if to > from {
                "a de la réserve"
            } else {
                "ne tient plus l'écran"
            },
            if to > from {
                format!(" (la pointe de {PEAK_S:.0} s)")
            } else {
                String::new()
            },
        )
    }

    /// (v496) Le cran d'économie `to` (plus haut : plus d'économie).
    fn change_eco(&mut self, to: usize, now: f64, budget: f32, hz: f32, measured: f32) -> String {
        let (from, predicted, lit) = (self.eco, self.predict_eco(to, measured), self.lit.v);
        self.eco = to;
        // Un cran rendu compte comme une montée (il peut rater, voir `HELD`).
        self.reset(now, to < from);
        self.taken = (to > from).then_some((from + 1, to, lit));
        format!(
            "économie des lumières : cran {to} sur {ECO_MAX} ({}) — la carte {} : {measured:.2} ms \
             par image au cran {from}{}, dont {lit:.2} pour les lumières, {predicted:.2} prévues, \
             pour {budget:.2} ms par image de l'écran ({hz:.0} Hz)",
            eco_describe(to, self.base.1),
            if to > from {
                "ne tient pas l'écran"
            } else {
                "tiendrait l'écran avec moins d'économie"
            },
            if to > from {
                String::new()
            } else {
                format!(" (la pointe de {PEAK_S:.0} s)")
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
            for rung in (0..RUNGS).rev() {
                let t = self.per_level[rung];
                if t <= 0.0 {
                    continue;
                }
                let part = 100.0 * t / shown;
                parts.push(if rung >= ECO_MAX {
                    let l = rung - ECO_MAX;
                    format!("niveau {l} ({}) {part:.0} %", describe(at(l, self.base)))
                } else {
                    let e = ECO_MAX - rung;
                    format!(
                        "économie {e} ({}) {part:.0} %",
                        eco_describe(e, self.base.1)
                    )
                });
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
        self.per_level = [0.0; RUNGS];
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
    /// monte ; (v496) elle prend les crans d'économie.
    #[test]
    fn the_rays_rise_while_the_card_holds_the_screen_and_stay_there() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (levels, logs) = run(&mut r, 0.0, 30.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(r.level(), 3, "{logs:#?}");
        assert_eq!(logs.len(), 3, "{logs:#?}");
        // Pas plus vite qu'un niveau toutes les 2 s ; (v496) ni avant d'avoir vu la pointe de
        // 3 s de mesures au niveau d'avant.
        let first = levels.iter().position(|&l| l == 1).unwrap();
        let third = levels.iter().position(|&l| l == 3).unwrap();
        assert!(
            (third - first) as f64 >= 2.0 * UP_DWELL.max(PEAK_S) * 144.0 - 2.0,
            "{first} {third}"
        );
        assert!(
            logs[2].contains("au niveau 2 (la pointe de 3 s)"),
            "{}",
            logs[2]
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
        // La partie intégrée (×8) : rien ne monte ; (v496) les crans d'économie, un par un
        // (aucun n'a encore été mesuré), jusqu'au dernier.
        let mut slow = Rays::default();
        slow.set_rate(Some(144.0));
        let (levels, logs) = run(&mut slow, 0.0, 30.0, 35.0, &|s| {
            card(s.vl_scale, s.vl_steps, 8.0)
        });
        assert!(levels.iter().all(|&l| l == 0), "{logs:?}");
        assert!(
            logs.iter()
                .all(|l| l.starts_with("économie des lumières : ")),
            "{logs:#?}"
        );
        assert_eq!(slow.eco(), ECO_MAX, "{logs:#?}");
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

    /// (v496) Son portable en soirée (11 décembre) : la charge de la carte bat avec la musique.
    /// Ici une carte deux fois plus rapide que le PC fixe, dont chaque temps fort (0,12 s
    /// toutes les demi-secondes) coûte deux fois et demie le reste. Les rayons ne montent
    /// qu'aux niveaux dont les temps forts tiennent l'écran : le niveau 2 (5,2 ms aux temps
    /// forts) ; au niveau 3, ils en feraient 7,2 pour 6,9 ms par image de l'écran. Avant, la
    /// mesure prise entre deux temps forts (2,1 ms) y faisait monter, et la moyenne (jamais
    /// au-delà de 4,5 ms) ne faisait pas redescendre.
    #[test]
    fn the_rays_only_rise_where_the_peaks_of_the_music_hold_the_screen() {
        let frame = std::cell::Cell::new(0u64);
        let beat = |s: &DynSettings| {
            let t = frame.get() as f64 / 144.0;
            frame.set(frame.get() + 1);
            let k = if t % 0.5 < 0.12 { 2.5 } else { 1.0 };
            card(s.vl_scale, s.vl_steps, 0.5 * k)
        };
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (levels, logs) = run(&mut r, 0.0, 90.0, 144.0, &beat);
        assert_eq!(r.level(), 2, "{logs:#?}");
        assert!(levels.iter().all(|&l| l <= 2), "{logs:#?}");
        assert_eq!(logs.len(), 2, "{logs:#?}");
        // Aucune image au-delà de celle de l'écran.
        let budget = 1000.0 / 144.0;
        for l in 0..=2 {
            let (k, steps) = at(l, (4, 16));
            assert!(card(k, steps, 0.5 * 2.5).whole < budget, "{l}");
        }
        let (k, steps) = at(3, (4, 16));
        assert!(card(k, steps, 0.5 * 2.5).whole > budget);
        // Une image bloquée seule (50 ms une fois par seconde) n'est pas une pointe : sans les
        // temps forts, la même carte monte au niveau 4 (5,1 ms ; le niveau 5 en ferait 6,9).
        let frame = std::cell::Cell::new(0u64);
        let stalls = |s: &DynSettings| {
            frame.set(frame.get() + 1);
            let mut g = card(s.vl_scale, s.vl_steps, 0.5);
            if frame.get().is_multiple_of(144) {
                g.whole = 50.0;
            }
            g
        };
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (_, logs) = run(&mut r, 0.0, 60.0, 144.0, &stalls);
        assert_eq!(r.level(), 4, "{logs:#?}");
    }

    /// (v496) Une charge qui passe l'écran d'un coup, pour un dixième de seconde : la descente
    /// n'attend pas que la moyenne d'un quart de seconde le dise (`OVER_S`).
    #[test]
    fn the_rays_come_down_before_the_average_says_so() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        run(&mut r, 0.0, 30.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.0)
        });
        assert_eq!(r.level(), 3);
        // 5,7 ms au niveau 3 ; +30 % : 7,4 ms, au-delà des 6,9 de l'écran.
        let (levels, logs) = run(&mut r, 30.0, 1.0, 144.0, &|s| {
            card(s.vl_scale, s.vl_steps, 1.3)
        });
        let first = levels.iter().position(|&l| l < 3).unwrap();
        assert!(first <= (OVER_S * 144.0) as usize + 2, "{first} {logs:#?}");
    }

    /// Sa scène de soirée sur le PC fixe (11 décembre, 115 à 119 images par seconde pour
    /// 144 Hz) : 7,9 ms par image sur la carte, dont les lumières 1,54, celles de l'eau et du
    /// verre 0,55, les miroirs 0,8, les rayons 2,1 et leur reprise 0,36. Chaque cran d'économie
    /// garde ici de ces trois premières passes : 85 %, 70 %, 62 %, 50 %, 45 %.
    fn party(s: &DynSettings, scale: f32) -> GpuTimes {
        let keep = [1.0, 0.85, 0.7, 0.62, 0.5, 0.45, 0.42, 0.4][usize::from(s.economy)] * scale;
        let px = (4.0 / s.vl_scale as f32).powi(2);
        let march = 2.1 * px * s.vl_steps as f32 / 16.0 * scale;
        let resume = 0.36 * px * scale;
        let (lights, water, mirror) = (1.54 * keep, 0.55 * keep, 0.8 * keep);
        GpuTimes {
            lights,
            water,
            mirror,
            volumetric: march,
            vl_resume: resume,
            whole: 2.55 * scale + lights + water + mirror + march + resume,
            whole_n: 1,
            ..GpuTimes::default()
        }
    }

    /// (v496) « À la vitesse de l'écran quoi qu'il arrive » : sa scène de soirée ne tient pas
    /// les 144 Hz aux réglages (7,9 ms pour 6,9). Les crans d'économie sont pris un par un tant
    /// qu'aucun n'a été mesuré, et pas plus qu'il n'en faut : au deuxième (le verre par sa
    /// carte, les rayons à 12 pas : 6,5 ms), la carte tient l'écran. La scène allégée, ils sont
    /// rendus, puis les rayons se lissent de nouveau. De retour, les crans mesurés sont repris
    /// d'un coup.
    #[test]
    fn the_lights_are_spared_when_the_card_does_not_hold_the_screen() {
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (levels, logs) = run(&mut r, 0.0, 20.0, 125.0, &|s| party(s, 1.0));
        assert!(levels.iter().all(|&l| l == 0));
        assert_eq!(r.eco(), 2, "{logs:#?}");
        assert_eq!(logs.len(), 4, "{logs:#?}");
        assert!(
            logs[0].starts_with(
                "économie des lumières : cran 1 sur 7 (le verre par sa carte pour les lumières \
                 faibles) — la carte ne tient pas l'écran : 7.90 ms par image au cran 0, dont \
                 4.99 pour les lumières, "
            ),
            "{}",
            logs[0]
        );
        assert!(
            logs[1].starts_with("économie des lumières : le cran 1 rend 0.43 ms par image ici"),
            "{}",
            logs[1]
        );
        assert!(
            logs[2].contains("cran 2 sur 7 (le verre par sa carte, rayons à 12 pas)"),
            "{}",
            logs[2]
        );
        let base = DynSettings {
            vl_scale: 4,
            vl_steps: 16,
            volumetric: true,
            ..DynSettings::default()
        };
        let st = r.apply(&base);
        assert_eq!((st.economy, st.vl_scale, st.vl_steps), (2, 4, 12));
        assert!(party(&st, 1.0).whole < DOWN * 1000.0 / 144.0);
        // Le bilan le dit.
        let line = r.summary_at(61.0).unwrap();
        assert!(
            line.contains("économie 2 (le verre par sa carte, rayons à 12 pas)"),
            "{line}"
        );
        // La scène allégée (moitié moins de travail) : les crans sont rendus un par un, sur la
        // pointe de 3 s, puis les rayons montent.
        let (_, logs) = run(&mut r, 61.0, 40.0, 144.0, &|s| party(s, 0.5));
        assert_eq!(r.eco(), 0, "{logs:#?}");
        assert!(r.level() >= 1, "{logs:#?}");
        assert!(
            logs[0].contains("cran 1 sur 7") && logs[0].contains("tiendrait l'écran avec moins"),
            "{}",
            logs[0]
        );
        // De retour sur la scène lourde : les rayons aux réglages, puis les deux crans mesurés
        // d'un coup.
        let (levels, logs) = run(&mut r, 101.0, 5.0, 125.0, &|s| party(s, 1.0));
        assert_eq!((r.level(), r.eco()), (0, 2), "{logs:#?}");
        assert_eq!(levels.last(), Some(&0));
        assert!(
            logs.iter().any(|l| l.contains("les crans 1 à 2 rendent")),
            "{logs:#?}"
        );
    }

    /// (v496) Les crans d'économie : les pas des rayons (jamais moins de 8, jamais plus que
    /// ceux du joueur), rien d'autre des réglages ; sans lumières à l'écran, aucun n'est pris ;
    /// une carte qui ne tient pas l'écran même au dernier y reste.
    #[test]
    fn the_economy_steps_only_touch_what_they_say() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6, 7].map(|e| eco_steps(e, 16)),
            [16, 16, 12, 12, 8, 8, 8, 8]
        );
        // (v512) Les crans 6 et 7 : seulement la limite du rendu au mieux, plus près de l'œil.
        assert_eq!(
            (0..=ECO_MAX).map(near_radius).collect::<Vec<_>>(),
            [8.0, 8.0, 8.0, 8.0, 8.0, 8.0, 5.0, 3.0]
        );
        assert_eq!([2, 4].map(|e| eco_steps(e, 48)), [36, 24]);
        assert_eq!([2, 5].map(|e| eco_steps(e, 8)), [8, 8]);
        assert_eq!([2, 5].map(|e| eco_steps(e, 6)), [6, 6]);
        for e in 1..=ECO_MAX {
            assert_ne!(eco_describe(e, 16), eco_describe(e - 1, 16));
        }
        let base = DynSettings {
            vl_scale: 4,
            vl_steps: 16,
            volumetric: true,
            ..DynSettings::default()
        };
        let mut r = Rays {
            eco: 4,
            ..Rays::default()
        };
        let s = r.apply(&base);
        assert_eq!((s.economy, s.vl_steps), (4, 8));
        assert_eq!(
            DynSettings {
                economy: 0,
                vl_steps: 16,
                ..s
            },
            base
        );
        // Une image lourde sans lumières (la scène seule) : rien à économiser.
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (_, logs) = run(&mut r, 0.0, 20.0, 100.0, &|_| GpuTimes {
            scene: 9.0,
            whole: 9.5,
            whole_n: 1,
            ..GpuTimes::default()
        });
        assert_eq!((r.level(), r.eco()), (0, 0), "{logs:#?}");
        assert!(logs.is_empty());
        // Son portable en soirée (trois fois la charge du PC fixe) : jusqu'au dernier cran.
        let mut r = Rays::default();
        r.set_rate(Some(144.0));
        let (_, logs) = run(&mut r, 0.0, 30.0, 60.0, &|s| party(s, 3.0));
        assert_eq!(r.eco(), ECO_MAX, "{logs:#?}");
        // Sans fréquence de l'écran : rien.
        let mut r = Rays::default();
        run(&mut r, 0.0, 30.0, 60.0, &|s| party(s, 3.0));
        assert_eq!(r.eco(), 0);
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
