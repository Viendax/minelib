//! Détection des scripts par le garant vérificateur, en rejouant les entrées des joueurs.
//!
//! Bunny hop : un saut pris au tout premier pas au sol (« parfait ») évite la friction ;
//! un humain qui appuie une fois par saut n'y arrive qu'environ une fois sur trois
//! (fenêtre de 1/64 s). Un script le réussit à tous les coups. Seuils choisis pour qu'un
//! humain n'y arrive jamais (moins d'une chance sur dix milliards, même pour un joueur
//! qui réussirait la moitié de ses sauts) :
//! - 25 sauts parfaits de suite, chacun avec un seul appui pendant le vol ;
//! - sur la partie, au moins 40 sauts enchaînés dont 95 % parfaits, ou 80 dont 85 %.
//!
//! Macro : plus de 9 appuis sur saut en 300 ms (plus de 30 par seconde), impossible avec
//! une touche du clavier ou un bouton de souris (la molette ne peut pas servir à sauter).
//!
//! (v505) Les familles du FPS en ligne (`FamilyTracker`) : une vue plus rapide qu'un stick chez
//! un joueur qui déclare une manette (« s'il dit au jeu j'ai une manette alors qu'il est à la
//! souris », Viendax, 12 décembre), et un joueur qui commande avec une famille plus forte que
//! celle de sa partie.

use std::collections::{HashMap, VecDeque};

/// Pas de simulation par seconde (voir `session::SIM_TICK`).
const TICKS_PER_S: u32 = 256;
/// Vol minimal d'un vrai saut (pas) : 0,25 s.
const MIN_AIR: u32 = TICKS_PER_S / 4;
/// Saut « enchaîné » : repris au plus 1/16 s après l'atterrissage.
const CHAIN_GROUND: u32 = TICKS_PER_S / 16;
pub const PERFECT_RUN: u32 = 25;
const SPAM_PRESSES: usize = 10;
const SPAM_WINDOW: u32 = TICKS_PER_S * 3 / 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Finding {
    /// Sauts parfaits de suite (un seul appui chacun).
    PerfectRun(u32),
    /// Sur la partie : sauts enchaînés, dont parfaits.
    PerfectRate { chained: u32, perfect: u32 },
    /// Appuis sur saut dans la fenêtre de 300 ms.
    Spam(usize),
    /// (v505) Une vue plus rapide qu'un stick chez qui déclarait une manette : combien de fois
    /// (à une seconde au moins l'une de l'autre), et la plus rapide (degrés par seconde).
    VueTropRapide { fois: u32, deg_s: u32 },
    /// (v505) Il a commandé avec une famille plus forte que celle de sa partie (`de` : la
    /// partie, `a` : la sienne).
    Changement { de: u8, a: u8 },
}

impl Finding {
    pub fn kind(&self) -> u8 {
        match self {
            Finding::Spam(_) => minelib_net::proto::CHEAT_MACRO,
            Finding::VueTropRapide { .. } => minelib_net::proto::CHEAT_VUE_MANETTE,
            Finding::Changement { .. } => minelib_net::proto::CHEAT_CHANGE_FAMILLE,
            _ => minelib_net::proto::CHEAT_BHOP_SCRIPT,
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Finding::PerfectRun(n) => format!("{n} sauts parfaits de suite"),
            Finding::PerfectRate { chained, perfect } => {
                format!("{perfect} sauts parfaits sur {chained} enchaînés")
            }
            Finding::Spam(n) => format!("{n} appuis sur saut en 0,3 s"),
            Finding::VueTropRapide { fois, deg_s } => format!(
                "vue jusqu'à {deg_s}°/s, {fois} fois (un stick : {}°/s au plus)",
                STICK_MAX_DEG_S.0 as u32
            ),
            Finding::Changement { de, a } => format!(
                "partie {}, il a joué {}",
                crate::familles::nom(*de),
                crate::familles::nom(*a)
            ),
        }
    }
}

/// (v505) Ce que le jeu permet à un stick : la vue tourne de 300°/s de côté et 190 de haut en
/// bas, stick à fond (`manette::VUE_DEG_S`), fois sa vitesse réglée, au plus 3 (`Session::
/// pad_sensitivity`). La lunette ne fait que ralentir.
pub const STICK_MAX_DEG_S: (f32, f32) = (900.0, 570.0);
/// Marge : un pas de plus ou de moins entre deux images du jeu fausse la mesure d'autant.
const STICK_MARGE: f32 = 1.4;
/// La vitesse se mesure entre deux images du jeu (les pas où la vue a changé) d'au moins
/// `MESURE_MIN` d'écart, parmi celles des `MESURE_FENETRE` derniers pas. (Le premier
/// changement de la mesure n'y compte pas : il dit ce qui s'est passé avant lui.)
const MESURE_MIN: u32 = TICKS_PER_S * 3 / 100;
const MESURE_FENETRE: u32 = TICKS_PER_S * 15 / 100;
/// Un saut de plus de tant de degrés d'un pas à l'autre n'est pas un geste : la vue a été
/// remise (la mesure repart de zéro).
const REMISE_DEG: f32 = 90.0;
/// Après une réapparition, un changement de phase (une manche qui commence), une remise :
/// tant de pas ne comptent pas.
const CALME: u32 = TICKS_PER_S / 4;
/// Il faut tant de mesures trop rapides, à une seconde au moins l'une de l'autre.
const DEPASSEMENTS: u32 = 2;

/// (v505) La vue d'un joueur, pas à pas.
#[derive(Default)]
struct Vue {
    /// Les pas où sa vue a changé : (pas, lacet, tangage), en degrés.
    changes: VecDeque<(u32, f32, f32)>,
    /// La vue du pas d'avant, et la phase de la partie.
    avant: Option<(f32, f32)>,
    phase: u8,
    vivant: bool,
    /// Rien ne se mesure avant ce pas.
    calme: u32,
    fois: u32,
    dernier: Option<u32>,
    pire: f32,
    vue_dite: bool,
    change_dit: bool,
}

/// (v505) L'écart entre deux angles (degrés), de -180 à 180.
fn ecart(a: f32, b: f32) -> f32 {
    (a - b + 180.0).rem_euclid(360.0) - 180.0
}

/// (v505) Les familles du FPS en ligne, vues par le garant vérificateur en rejouant les entrées
/// (`NetInput::famille`, le regard de chaque pas) :
/// - **une vue plus rapide qu'un stick** chez un joueur qui déclare une manette : sa vitesse
///   se mesure entre deux images de son jeu (les pas où sa vue change) ; au-delà de ce que le jeu
///   permet à un stick (`STICK_MAX_DEG_S`, avec une marge), deux fois à une seconde d'écart au
///   moins : la souris (ou un jeu modifié). Ni mort, ni juste après une réapparition ou le début
///   d'une manche (la vue y est remise), ni un saut de plus de 90° d'un pas à l'autre ;
/// - **un changement vers une famille plus forte que la partie** (la souris dans une partie de
///   manettes), une fois par joueur : le relais le compte.
#[derive(Default)]
pub struct FamilyTracker {
    joueurs: HashMap<u64, Vue>,
    found: Vec<(u64, Finding)>,
    /// La famille de la partie (`Response::RoomFamily` ; 0 : inconnue, rien n'est dit).
    pub partie: u8,
}

impl FamilyTracker {
    /// Un pas du joueur `who` : son regard (radians), la famille qu'il déclare, en vie ou non,
    /// la phase de la partie.
    pub fn observe(
        &mut self,
        who: u64,
        tick: u32,
        look: (f32, f32),
        famille: u8,
        vivant: bool,
        phase: u8,
    ) {
        use minelib_net::proto::{famille_force, FAMILLE_MANETTE};
        let partie = self.partie;
        let t = self.joueurs.entry(who).or_default();
        if partie != 0
            && famille != 0
            && !t.change_dit
            && famille_force(famille) > famille_force(partie)
        {
            t.change_dit = true;
            self.found.push((
                who,
                Finding::Changement {
                    de: partie,
                    a: famille,
                },
            ));
        }
        let (y, p) = (look.0.to_degrees(), look.1.to_degrees());
        let remise = t
            .avant
            .is_some_and(|(ay, ap)| ecart(y, ay).abs() > REMISE_DEG || (p - ap).abs() > REMISE_DEG);
        if phase != t.phase || (vivant && !t.vivant) || remise {
            t.changes.clear();
            t.calme = tick + CALME;
        }
        let change = t.avant != Some((y, p));
        t.avant = Some((y, p));
        t.phase = phase;
        t.vivant = vivant;
        if !vivant || famille != FAMILLE_MANETTE || t.vue_dite {
            t.changes.clear();
            return;
        }
        if tick < t.calme {
            t.changes.clear();
            return;
        }
        if change {
            t.changes.push_back((tick, y, p));
        }
        while t
            .changes
            .front()
            .is_some_and(|&(k, _, _)| tick.saturating_sub(k) > MESURE_FENETRE)
        {
            t.changes.pop_front();
        }
        let (Some(&(k0, y0, p0)), Some(&(k1, y1, p1))) = (t.changes.front(), t.changes.back())
        else {
            return;
        };
        let duree = k1.saturating_sub(k0);
        if duree < MESURE_MIN {
            return;
        }
        let s = duree as f32 / TICKS_PER_S as f32;
        let (vy, vp) = (ecart(y1, y0).abs() / s, (p1 - p0).abs() / s);
        let trop = vy > STICK_MAX_DEG_S.0 * STICK_MARGE || vp > STICK_MAX_DEG_S.1 * STICK_MARGE;
        if !trop {
            return;
        }
        t.pire = t.pire.max(vy).max(vp);
        if t.dernier
            .is_none_or(|d| tick.saturating_sub(d) >= TICKS_PER_S)
        {
            t.fois += 1;
            t.dernier = Some(tick);
        }
        if t.fois >= DEPASSEMENTS {
            t.vue_dite = true;
            self.found.push((
                who,
                Finding::VueTropRapide {
                    fois: t.fois,
                    deg_s: t.pire.round() as u32,
                },
            ));
        }
    }

    /// Ce qui a été trouvé depuis la dernière fois (une fois chaque chose par joueur).
    pub fn take_found(&mut self) -> Vec<(u64, Finding)> {
        std::mem::take(&mut self.found)
    }
}

#[derive(Default)]
struct Track {
    /// En l'air (après un saut), depuis tant de pas, et appuis pendant ce vol.
    air: Option<(u32, u32)>,
    /// Au sol depuis tant de pas après un vrai saut (fenêtre d'enchaînement).
    ground: Option<u32>,
    /// Le vol qui vient de finir : appuis pendant ce vol.
    last_presses: u32,
    run: u32,
    chained: u32,
    perfect: u32,
    presses: VecDeque<u32>,
    found: Option<Finding>,
}

/// Suivi des sauts de chaque joueur pendant le rejeu.
#[derive(Default)]
pub struct HopTracker {
    players: HashMap<u64, Track>,
}

impl HopTracker {
    /// Un pas du joueur `who` au pas `tick` : appui sur saut, au sol avant et après le
    /// pas, saut pris pendant ce pas.
    pub fn observe(
        &mut self,
        who: u64,
        tick: u32,
        pressed: bool,
        ground_before: bool,
        ground_after: bool,
        jumped: bool,
    ) {
        let t = self.players.entry(who).or_default();
        if t.found.is_some() {
            return;
        }
        if pressed {
            t.presses.push_back(tick);
            while t
                .presses
                .front()
                .is_some_and(|&p| tick.saturating_sub(p) > SPAM_WINDOW)
            {
                t.presses.pop_front();
            }
            if t.presses.len() >= SPAM_PRESSES {
                t.found = Some(Finding::Spam(t.presses.len()));
                return;
            }
        }
        if jumped {
            // Repris depuis le sol après un vrai saut : enchaîné ; parfait s'il part dès le
            // premier pas au sol, avec un seul appui pendant le vol précédent.
            if let Some(g) = t.ground.take() {
                if g <= CHAIN_GROUND {
                    t.chained += 1;
                    if g <= 1 {
                        t.perfect += 1;
                        if t.last_presses == 1 {
                            t.run += 1;
                        } else {
                            t.run = 0;
                        }
                    } else {
                        t.run = 0;
                    }
                }
            } else {
                t.run = 0;
            }
            t.air = Some((0, 0));
            if t.run >= PERFECT_RUN {
                t.found = Some(Finding::PerfectRun(t.run));
            }
            let (c, p) = (t.chained, t.perfect);
            if (c >= 40 && p * 100 >= c * 95) || (c >= 80 && p * 100 >= c * 85) {
                t.found = Some(Finding::PerfectRate {
                    chained: c,
                    perfect: p,
                });
            }
            return;
        }
        match (&mut t.air, ground_before, ground_after) {
            // En vol.
            (Some((air, presses)), _, false) => {
                *air += 1;
                if pressed {
                    *presses += 1;
                }
            }
            // Atterrissage.
            (Some((air, presses)), _, true) => {
                let (a, p) = (*air, *presses + pressed as u32);
                t.air = None;
                if a >= MIN_AIR {
                    t.ground = Some(1);
                    t.last_presses = p;
                } else {
                    t.ground = None;
                    t.run = 0;
                }
            }
            // Au sol : la fenêtre d'enchaînement passe.
            (None, true, true) => {
                if let Some(g) = &mut t.ground {
                    *g += 1;
                    if *g > CHAIN_GROUND {
                        t.ground = None;
                        t.run = 0;
                    }
                }
            }
            // Tombé d'un rebord sans sauter : un vol qui ne compte pas.
            (None, _, false) => {
                t.ground = None;
            }
            _ => {}
        }
    }

    /// Triches trouvées (une par joueur), à signaler une seule fois.
    pub fn take_found(&mut self) -> Vec<(u64, Finding)> {
        let mut out = Vec::new();
        for (who, t) in &mut self.players {
            if let Some(f) = &t.found {
                if t.run != u32::MAX {
                    out.push((*who, f.clone()));
                    // Marque « déjà signalé » sans effacer la preuve (on n'observe plus).
                    t.run = u32::MAX;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod familles_tests {
    use super::*;
    use minelib_net::proto::{FAMILLE_CLAVIER, FAMILLE_MANETTE, FAMILLE_TACTILE};

    /// Un joueur joue `secondes` à `fps` images par seconde, sa vue tournant à `deg_s` degrés par
    /// seconde de côté ; chaque pas porte le regard de la dernière image (comme son jeu
    /// l'envoie). Rend ce que le garant a trouvé.
    fn joue(
        f: &mut FamilyTracker,
        famille: u8,
        deg_s: f32,
        fps: f32,
        secondes: f32,
        debut: u32,
    ) -> Vec<Finding> {
        let pas = (secondes * TICKS_PER_S as f32) as u32;
        let image = TICKS_PER_S as f32 / fps;
        // La vue repart d'où elle était (`dernier_regard`).
        let mut yaw = f
            .joueurs
            .get(&1)
            .and_then(|v| v.avant)
            .map_or(0.0, |(y, _)| y.to_radians());
        let mut prochaine = 0.0f32;
        let mut out = Vec::new();
        for k in 0..pas {
            if k as f32 >= prochaine {
                // Une image : la vue a tourné du temps de l'image.
                yaw += (deg_s * image / TICKS_PER_S as f32).to_radians();
                prochaine += image;
            }
            f.observe(1, debut + k, (yaw, 0.1), famille, true, 2);
            out.extend(f.take_found().into_iter().map(|(_, x)| x));
        }
        out
    }

    /// « S'il dit au jeu j'ai une manette alors qu'il est à la souris » : un stick ne tourne
    /// jamais la vue plus vite que le jeu ne le permet, même à 20 images par seconde, même à la
    /// vitesse réglée la plus haute ; la souris, si (un demi-tour en 0,1 s).
    #[test]
    fn une_vue_plus_rapide_qu_un_stick() {
        for fps in [20.0, 30.0, 60.0, 144.0, 240.0] {
            let mut f = FamilyTracker {
                partie: FAMILLE_MANETTE,
                ..Default::default()
            };
            let trouve = joue(&mut f, FAMILLE_MANETTE, STICK_MAX_DEG_S.0, fps, 5.0, 0);
            assert!(
                trouve.is_empty(),
                "un stick à fond à {fps} images/s : {trouve:?}"
            );
        }
        // La souris : des demi-tours en 0,1 s (1 800°/s), deux à deux secondes d'écart.
        let mut f = FamilyTracker {
            partie: FAMILLE_MANETTE,
            ..Default::default()
        };
        assert!(joue(&mut f, FAMILLE_MANETTE, 100.0, 60.0, 1.0, 0).is_empty());
        let un = joue(&mut f, FAMILLE_MANETTE, 1800.0, 60.0, 0.1, 256);
        assert!(un.is_empty(), "une fois ne suffit pas");
        joue(&mut f, FAMILLE_MANETTE, 0.0, 60.0, 2.0, 300);
        let deux = joue(&mut f, FAMILLE_MANETTE, 1800.0, 60.0, 0.1, 812);
        assert!(
            matches!(deux.as_slice(), [Finding::VueTropRapide { fois: 2, .. }]),
            "{deux:?}"
        );
        assert_eq!(deux[0].kind(), minelib_net::proto::CHEAT_VUE_MANETTE);
        // Dit une seule fois.
        joue(&mut f, FAMILLE_MANETTE, 0.0, 60.0, 2.0, 900);
        assert!(joue(&mut f, FAMILLE_MANETTE, 1800.0, 60.0, 0.1, 1500).is_empty());
    }

    /// Ce qui n'est pas un geste ne compte pas : la vue remise d'un coup (réapparition, début de
    /// manche), un mort qui regarde ailleurs, un joueur qui ne déclare pas de manette.
    #[test]
    fn ce_qui_n_est_pas_un_geste_ne_compte_pas() {
        let mut f = FamilyTracker {
            partie: FAMILLE_CLAVIER,
            ..Default::default()
        };
        // La souris dans une partie de clavier-souris : rien.
        joue(&mut f, FAMILLE_CLAVIER, 0.0, 60.0, 0.5, 0);
        assert!(joue(&mut f, FAMILLE_CLAVIER, 3000.0, 60.0, 3.0, 128).is_empty());
        // Une manette dont la vue est remise de 170° à chaque manche.
        let mut g = FamilyTracker {
            partie: FAMILLE_MANETTE,
            ..Default::default()
        };
        let mut found = Vec::new();
        for manche in 0..6u32 {
            let t0 = manche * 512;
            let yaw = if manche % 2 == 0 {
                0.0
            } else {
                170f32.to_radians()
            };
            for k in 0..512 {
                g.observe(
                    2,
                    t0 + k,
                    (yaw + k as f32 * 0.001, 0.0),
                    FAMILLE_MANETTE,
                    true,
                    manche as u8,
                );
                found.extend(g.take_found());
            }
        }
        assert!(found.is_empty(), "{found:?}");
        // Mort, il regarde ailleurs aussi vite qu'il veut.
        for k in 0..512u32 {
            g.observe(
                3,
                4000 + k,
                ((k as f32 * 20.0).to_radians(), 0.0),
                FAMILLE_MANETTE,
                false,
                9,
            );
        }
        assert!(g.take_found().is_empty());
    }

    /// La souris dans une partie de manettes (ou une manette dans une partie au doigt) : un
    /// changement, dit une fois au relais ; une famille moins forte que la partie : rien.
    #[test]
    fn un_changement_vers_une_famille_plus_forte() {
        let mut f = FamilyTracker {
            partie: FAMILLE_MANETTE,
            ..Default::default()
        };
        joue(&mut f, FAMILLE_TACTILE, 10.0, 60.0, 0.5, 0);
        assert!(f.take_found().is_empty());
        let c = joue(&mut f, FAMILLE_CLAVIER, 10.0, 60.0, 0.5, 200);
        assert_eq!(
            c,
            vec![Finding::Changement {
                de: FAMILLE_MANETTE,
                a: FAMILLE_CLAVIER
            }]
        );
        assert_eq!(c[0].kind(), minelib_net::proto::CHEAT_CHANGE_FAMILLE);
        assert!(joue(&mut f, FAMILLE_CLAVIER, 10.0, 60.0, 0.5, 400).is_empty());
        // Famille de la partie inconnue (relais d'avant) : rien.
        let mut g = FamilyTracker::default();
        assert!(joue(&mut g, FAMILLE_CLAVIER, 10.0, 60.0, 0.5, 0).is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{MoveInput, Player};
    use glam::Vec3;
    use minelib_world::{BlockId, ChunkPos, World};

    fn flat() -> World {
        let mut w = World::new(0);
        for dz in -2..=2 {
            for dx in -2..=2 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        for z in -40..40 {
            for x in -40..40 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        w
    }

    /// Petit générateur pseudo-aléatoire (reproductible).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f32) / (u32::MAX >> 1) as f32
        }
        /// Loi normale (Box-Muller).
        fn normal(&mut self) -> f32 {
            let (a, b) = (self.next().max(1e-6), self.next());
            (-2.0 * a.ln()).sqrt() * (std::f32::consts::TAU * b).cos()
        }
    }

    /// Joue `secs` secondes de bunny hop en mode FPS : `press(rng, pas avant
    /// l'atterrissage prévu, pas passés au sol (0 en l'air))` dit s'il appuie à ce pas.
    /// Rend ce qui est trouvé.
    fn hop(
        secs: f32,
        mut press: impl FnMut(&mut Rng, i32, i32) -> bool,
        seed: u64,
    ) -> Option<Finding> {
        let w = flat();
        let mut p = Player::new(Vec3::new(0.5, 11.0, 0.5));
        let mut rng = Rng(seed);
        let mut tr = HopTracker::default();
        let dt = 1.0 / TICKS_PER_S as f32;
        let mut grounded = 0;
        for tick in 0..(secs * TICKS_PER_S as f32) as u32 {
            // Pas avant l'atterrissage (chute libre prévue : y et vitesse).
            let until = if p.on_ground {
                0
            } else {
                let (y, v) = (p.pos.y - 11.0, p.vel.y);
                let g = crate::player::cs::GRAVITY;
                let t = (v + (v * v + 2.0 * g * y.max(0.0)).sqrt()) / g;
                (t / dt).round() as i32
            };
            // Départ arrêté, ou saut raté (resté au sol) : on rappuie, comme un joueur.
            grounded = if p.on_ground { grounded + 1 } else { 0 };
            let pressed = press(&mut rng, until, grounded) || tick == 0 || grounded == 30;
            let m = MoveInput {
                forward: 1.0,
                fps: true,
                jump_pressed: pressed,
                sprint: true,
                ..Default::default()
            };
            let before = p.on_ground;
            p.update(&w, &m, dt);
            let jumped = before && !p.on_ground && p.vel.y > 0.0;
            tr.observe(1, tick, pressed, before, p.on_ground, jumped);
            if p.pos.x > 35.0 || p.pos.z > 35.0 {
                p.pos = Vec3::new(0.5, p.pos.y, 0.5);
            }
        }
        tr.take_found().pop().map(|f| f.1)
    }

    #[test]
    fn bhop_scripts_are_caught_and_humans_are_not() {
        // Script 1 : un appui pile au pas d'avant l'atterrissage.
        let found = hop(30.0, |_, until, ground| ground == 0 && until == 1, 1);
        assert!(matches!(found, Some(Finding::PerfectRun(_))), "{found:?}");
        // Script 2 : instant tiré au hasard dans la fenêtre de 1/64 s.
        let mut want = 0;
        let found = hop(
            30.0,
            move |r, until, ground| {
                if ground > 0 {
                    return false;
                }
                if until == 5 {
                    want = 1 + (r.next() * 1.99) as i32;
                }
                until == want
            },
            2,
        );
        assert!(found.is_some(), "script au hasard : {found:?}");
        // Script 3 : rafale d'appuis à chaque image (144 im/s) près du sol.
        let found = hop(
            10.0,
            |_, until, ground| ground == 0 && until < 40 && until % 2 == 0,
            3,
        );
        assert!(matches!(found, Some(Finding::Spam(_))), "{found:?}");
        // Script 4 « humanisé » : parfait 9 fois sur 10, raté exprès sinon.
        let found = hop(
            120.0,
            |r, until, ground| ground == 0 && until == if r.next() < 0.9 { 1 } else { 0 },
            4,
        );
        assert!(found.is_some(), "script humanisé à 90 % : {found:?}");
        // Humains : un appui par saut, en avance ou en retard de ±25 ms autour de
        // l'atterrissage (ce qu'un très bon joueur fait), plusieurs parties.
        for seed in 10..40 {
            let mut aim = None::<i32>;
            let found = hop(
                90.0,
                move |r, until, ground| {
                    if ground == 0 && until == 30 {
                        // Instant visé : 1 pas avant l'atterrissage, avec l'erreur humaine
                        // (en pas de 1/256 s, négatif : après l'atterrissage).
                        aim = Some(1 + (r.normal() * 25.0 / 3.9).round() as i32);
                    }
                    let hit = match aim {
                        Some(a) if a >= 0 => ground == 0 && until == a,
                        Some(a) => ground == -a,
                        None => false,
                    };
                    if hit {
                        aim = None;
                    }
                    hit
                },
                seed,
            );
            assert!(
                found.is_none(),
                "humain pris pour un script (graine {seed}) : {found:?}"
            );
        }
        // Humain qui martèle la touche (une dizaine d'appuis par seconde, irréguliers) :
        // jamais pris non plus.
        let mut next = 0i32;
        let found = hop(
            60.0,
            move |r, _, _| {
                next -= 1;
                if next <= 0 {
                    next = (TICKS_PER_S as f32 / 11.0 * (0.8 + 0.4 * r.next())) as i32;
                    true
                } else {
                    false
                }
            },
            7,
        );
        assert!(found.is_none(), "{found:?}");
    }
}
