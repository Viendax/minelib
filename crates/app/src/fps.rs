//! Mode FPS : 100 points de vie, armes (achat, tir, recul), balles traçantes et impacts.
//!
//! - **Achat** (touche B par défaut) : toutes les armes, avec leur prix. En solo il n'y a pas
//!   d'argent : le solde reste à 0 $ et les achats sont gratuits.
//! - **Tir** : clic gauche (maintenu pour les armes automatiques), R recharge, 1 / 2 arme
//!   principale / pistolet, clic droit : lunette des fusils qui en ont une.
//! - **Recul** : chaque arme suit un motif fixe (montée puis balayage gauche / droite), qui
//!   se retrouve à l'écran (la vue remonte) et dans la direction des balles ; il se remet à
//!   zéro quand on arrête de tirer. Imprécision plus forte en courant et en l'air.
//! - **Balles** : traçante lumineuse du canon jusqu'au point touché, étincelles à l'impact,
//!   impact sur le bloc. (v249) Les impacts, le sang et les marques des grenades restent
//!   jusqu'à la fin de la manche (`traces`).

use glam::{Mat4, Vec3};
use minelib_platform::Input;
use minelib_render::{Ui, VmVertex, NO_TEXTURE};
use minelib_world::raycast::raycast;
use minelib_world::World;

use crate::audio::Sfx;
use crate::equip::{self, Effect, Nade, Thrown};
use crate::weapons::{self, Category, WeaponDef, WEAPONS};

/// Facteur appliqué aux dégâts de chute en mode FPS.
const FALL_SCALE: f32 = 0.25;
pub const MAX_HP: u32 = 100;
const RANGE: f32 = 250.0;
const BULLET_SPEED: f32 = 300.0;
const TRACER_LEN: f32 = 3.0;
/// Champ de vision de la main et de l'arme (comme la main du mode bloc).
const VIEW_FOV: f32 = 70.0;

#[derive(Clone, Copy)]
pub struct Gun {
    pub def: usize,
    pub mag: u32,
    pub reserve: u32,
}

impl Gun {
    fn new(def: usize) -> Self {
        let d = &WEAPONS[def];
        Self {
            def,
            mag: d.magazine,
            reserve: d.reserve,
        }
    }
}

struct Tracer {
    from: Vec3,
    dir: Vec3,
    dist: f32,
    travelled: f32,
}

/// Entrées de tir pour une image.
#[derive(Default, Clone, Copy)]
pub struct Controls {
    pub trigger_pressed: bool,
    pub trigger_held: bool,
    /// Bouton de tir enfoncé, même hors jeu (menu ouvert, souris libre) : sert à attendre
    /// qu'il soit vraiment relâché après un clic de menu.
    pub trigger_down: bool,
    pub reload: bool,
    pub scope: bool,
    /// (v360) Bouton de la lunette tenu (une grenade part quand on le lâche).
    pub scope_held: bool,
    pub slot: Option<usize>,
    /// Arme précédente (Q), arme suivante (bascule principale / secondaire).
    pub last_weapon: bool,
    pub next_weapon: bool,
    /// Lâcher l'arme principale.
    pub drop: bool,
    /// Racheter la dernière arme achetée.
    pub rebuy: bool,
    /// Vitesse horizontale (m/s) et au sol ou non.
    pub speed: f32,
    pub on_ground: bool,
    /// Vitesse du joueur (élan donné aux grenades).
    pub vel: Vec3,
    /// Molette : +1 arme suivante, −1 précédente (couteau, pistolet, principale, grenades).
    pub wheel: i32,
    /// Touche d'une grenade précise.
    pub nade_key: Option<Nade>,
}

/// Ce que le joueur a en main.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sel {
    Primary,
    Secondary,
    Knife,
    Nade(Nade),
    /// La bombe (touche 5), quand on la porte.
    Bomb,
}

/// Article du menu d'achat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuyItem {
    Weapon(usize),
    Nade(Nade),
    /// Gilet, gilet + casque, kit de désamorçage (`game::ITEM_…`).
    Gear(u16),
}

/// Couleur d'une étincelle (elle brille : au-delà de 1).
const SPARK: [f32; 3] = [4.0, 2.6, 0.8];

/// (v372) Ce qu'une explosion projette : un éclat incandescent (il brille, refroidit en
/// volant) ou un morceau du sol (à la lumière du lieu). Il vole (pesanteur, air), rebondit
/// une fois sur les blocs.
#[derive(Clone, Copy, Debug)]
struct Ember {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    color: [f32; 3],
    glows: bool,
    /// Demi-largeur (blocs).
    size: f32,
}

/// (v372) Vitesse du son (blocs par seconde), et distance au-delà de laquelle une grenade
/// qui explose ne s'entend plus que comme un grondement lointain.
const SOUND_SPEED: f32 = 343.0;
const HE_FAR: f32 = 26.0;

/// (v264) Couleur des éclats d'une matière et leur élan ((v372) aussi pour ce qu'une
/// explosion arrache au sol).
fn chip(matter: crate::traces::Matter) -> ([f32; 3], f32) {
    use crate::traces::Matter;
    match matter {
        Matter::Metal => (SPARK, 1.0),
        Matter::Stone => ([0.50, 0.48, 0.45], 0.75),
        Matter::Wood => ([0.46, 0.32, 0.17], 0.7),
        Matter::Glass => ([0.85, 0.95, 1.0], 0.9),
        Matter::Soft => ([0.26, 0.19, 0.12], 0.55),
    }
}

/// (v372) Au plus autant d'éclats d'explosions en vol.
const MAX_EMBERS: usize = 600;
/// (v372) « Les effets disparaissent au bout de 5 minutes hors partie lancée » (s).
pub const TRACES_LIFE_S: f32 = 300.0;
/// (v372) Identifiant des lumières des explosions (cache du rendu).
const BLAST_LIGHT_ID: u64 = 0x7f1a_5410_0002_0000;

/// Équipement de la partie en ligne, tenu par l'hôte (repris de son HUD).
#[derive(Clone, Copy, Debug, Default)]
pub struct Online {
    pub team: u8,
    pub money: u32,
    pub armor: u8,
    pub helmet: bool,
    pub kit: bool,
    /// On porte la bombe.
    pub bomb: bool,
    pub can_buy: bool,
    /// Échauffement : achats gratuits.
    pub warmup: bool,
}

/// (v209) Le joueur regardé en spectateur : ce qu'il faut pour montrer son écran comme si
/// c'était soi (`Fps::mirror`). Rempli par `NetGame::watched`.
#[derive(Clone, Debug, Default)]
pub struct Watched {
    pub hp: u32,
    /// En main : code de `Fps::held_weapon` (arme, grenade, bombe, 255 : couteau).
    pub weapon: u8,
    /// Armes et grenades portées, quand on les connaît (hôte).
    pub guns: Option<(u8, u8)>,
    pub nades: Option<[u8; 5]>,
    pub online: Online,
    /// Munitions de l'arme en main (chargeur, réserve), rechargement restant (s), lunette :
    /// connus pour un bot.
    pub ammo: Option<(u32, u32)>,
    pub reload: Option<f32>,
    pub scoped: bool,
}

const GEAR: [(u16, &str); 3] = [
    (minelib_net::game::ITEM_KEVLAR, "Gilet"),
    (minelib_net::game::ITEM_HELMET, "Gilet+casque"),
    (minelib_net::game::ITEM_KIT, "Kit (CT)"),
];

fn gear_price(item: u16, o: &Online) -> u32 {
    use minelib_net::game::{ITEM_HELMET, ITEM_KEVLAR};
    match item {
        ITEM_KEVLAR => crate::cs::KEVLAR_PRICE,
        ITEM_HELMET if o.armor >= 100 => crate::cs::HELMET_PRICE - crate::cs::KEVLAR_PRICE,
        ITEM_HELMET => crate::cs::HELMET_PRICE,
        _ => crate::cs::KIT_PRICE,
    }
}

/// Icône d'équipement du bas d'écran : ce qu'elle représente et son modèle.
type LoadoutIcon = (Sel, Vec<weapons::Tri>);

/// Temps d'armement du R8 avant que le coup parte (CS : environ 0,4 s).
const R8_PRIME: f32 = 0.4;
/// Gris des bouffées de fumée (couleur linéaire, multipliée par leur teinte).
/// Arme sortie : délai avant de pouvoir tirer, frapper ou lancer (s).
pub const DEPLOY_S: f32 = 0.75;

/// Rayon du cône de tir (degrés) : droit à l'arrêt (sauf plombs et armes à lunette sans
/// lunette), plus le mouvement (rien
/// jusqu'à 34 % de la vitesse de course, puis de plus en plus large avec la vitesse, sans
/// plafond), ×2,5 en l'air ; la lunette la divise par 4. `settled` : immobile au sol
/// depuis au moins [`SETTLE_S`].
/// Temps immobile après lequel le tir sans lunette se resserre.
pub const SETTLE_S: f32 = 0.2;

pub fn spread_deg(
    def: &WeaponDef,
    speed: f32,
    on_ground: bool,
    scoped: bool,
    settled: bool,
) -> f32 {
    let run = crate::player::FPS_SPRINT;
    let moving = ((speed - run * 0.34) / (run * 0.66)).max(0.0);
    // À l'arrêt, la balle part droit (seul le recul la dévie) ; exceptions : les plombs
    // des fusils à pompe, et les armes à lunette tirées sans lunette (cône dont le rayon
    // grandit avec la distance : 4° pour les fusils de précision, 1,5° pour AUG / SG 553).
    let base = if def.pellets > 1 {
        def.spread
    } else if !def.scope.is_empty() && !scoped {
        let cone = if def.scope.len() > 1 { 4.0 } else { 1.5 };
        // Immobile depuis 0,2 s : 60 % plus précis.
        if settled {
            cone * 0.4
        } else {
            cone
        }
    } else {
        0.0
    };
    let mut spread = base + def.category.move_inaccuracy() * moving;
    if !on_ground {
        spread = spread * 2.5 + def.category.move_inaccuracy() * 0.5;
    }
    if scoped {
        spread *= 0.25;
    }
    spread
}

/// Temps pour glisser une cartouche dans un fusil à pompe (s).
const SHELL_S: f32 = 0.5;

/// (v445) Entaille du couteau : le mouvement de la vue (la souris) pris en compte, de
/// `SLASH_BEFORE` s avant le coup à `SLASH_AFTER` s après (l'entaille apparaît alors, avec
/// les étincelles, au moment du bruit de la lame). En dessous de `SLASH_STILL` (radians sur
/// tout ce temps), la souris est tenue pour immobile : sens au hasard, comme avant.
const SLASH_BEFORE: f32 = 0.1;
const SLASH_AFTER: f32 = 0.1;
const SLASH_STILL: f32 = 0.0175;

/// (v445) Coup de couteau qui a touché un bloc, dont l'entaille attend la fin du geste.
#[derive(Clone, Copy)]
struct PendingSlash {
    /// Temps avant de la poser (s).
    left: f32,
    /// Point touché, normale de la face, œil au moment du coup.
    at: Vec3,
    n: Vec3,
    eye: Vec3,
    /// Regard `SLASH_BEFORE` s avant le coup.
    from: Vec3,
}

/// (v445) Sens de l'entaille sur la face touchée (point `at`, normale `n`) : celui du point
/// visé quand le regard passe de `from` à `to`, vu depuis `eye` (« je fais une ligne
/// horizontale avec ma souris et du coup la trace du couteau elle aussi est horizontale »,
/// Viendax). `None` : souris presque immobile, ou face vue trop en biais.
fn slash_along(eye: Vec3, at: Vec3, n: Vec3, from: Vec3, to: Vec3) -> Option<Vec3> {
    if !(from.is_finite() && to.is_finite()) || from.angle_between(to) < SLASH_STILL {
        return None;
    }
    // Où le rayon `d` parti de l'œil coupe le plan de la face (s'il la voit de face).
    let on_plane = |d: Vec3| {
        let k = n.dot(d);
        (k < -0.05).then(|| eye + d * (n.dot(at - eye) / k))
    };
    let d = match (on_plane(from), on_plane(to)) {
        (Some(a), Some(b)) => b - a,
        _ => to - from,
    };
    let t = d - n * n.dot(d);
    (t.length_squared() > 1e-10).then(|| t.normalize())
}

/// (v518) Au doigt, dans le menu d'achat : rester appuyé tant de secondes sur un achat de cette
/// manche le revend (le clic droit de la souris).
const BUY_HOLD_S: f32 = 0.5;
/// (v518) Un doigt qui a glissé de plus que ça (unités de l'interface) ne revend pas.
const BUY_SLIDE: f32 = 6.0;

pub struct Fps {
    /// Tirs de cette image pour le multijoueur : arme, origine, direction de chaque plomb.
    pub shots: Vec<(u8, Vec3, Vec<Vec3>)>,
    /// Marqueur de touche (s restantes) et tir à la tête.
    pub hit_marker: (f32, bool),
    pub hp: u32,
    /// Solde : 0 en solo (les achats ne le changent pas).
    pub money: u32,
    primary: Option<Gun>,
    secondary: Option<Gun>,
    use_primary: bool,
    cooldown: f32,
    /// Temps restant avant que l'arme sortie soit prête (voir `DEPLOY_S`).
    deploy: f32,
    reload: Option<f32>,
    /// Balles tirées dans la rafale en cours (motif de recul), et temps depuis le dernier tir.
    spray_n: u32,
    since_shot: f32,
    /// Recul de la vue (degrés) : vers le haut, vers la droite.
    pub punch: (f32, f32),
    /// Temps passé immobile au sol (s).
    still: f32,
    /// Le clic d'achat est encore tenu : pas de tir avant qu'il soit relâché.
    hold_fire: bool,
    /// Sons à jouer (délai en s, volume selon la distance), vidés par la session à chaque image.
    pub sounds: Vec<(crate::audio::Sfx, f32, f32)>,
    /// Imprécision actuelle (degrés), pour l'écart du viseur.
    cur_spread: f32,
    /// Lunette : 0 sans, sinon numéro du grossissement (1 = ×2, 2 = ×4).
    pub scoped: u8,
    /// Dernière arme achetée (racheter).
    last_bought: Option<usize>,
    tracers: Vec<Tracer>,
    /// Éclats des impacts : place, vitesse, âge, couleur. (v264) Selon la matière touchée
    /// (`debris`) : étincelles sur le métal seulement.
    sparks: Vec<(Vec3, Vec3, f32, [f32; 3])>,
    /// (v372) Ce qu'une explosion projette : éclats incandescents, morceaux du sol.
    embers: Vec<Ember>,
    /// (v249) Sang, impacts de balles, marques des grenades : gardés jusqu'à la fin de la
    /// manche ; (v372) hors d'une partie lancée, cinq minutes (`expire_traces`).
    traces: crate::traces::Traces,
    /// (v209) Flashs éclatées pas encore lues par la minimap (`take_flashes`).
    flashes: Vec<Vec3>,
    flash: f32,
    kick: f32,
    /// Dual Berettas : le pistolet de gauche vient de tirer (ils tirent l'un après l'autre).
    left_fired: bool,
    pub buy_open: bool,
    /// (v518) Au doigt (pas de clic droit), dans le menu d'achat : le doigt posé depuis tant
    /// de secondes, et s'il a glissé (rester appuyé sans glisser sur un achat de cette manche
    /// le revend, `buy_input`) ; et si le dernier appui venait d'un doigt (ce que dit l'aide).
    buy_press: Option<(f32, bool)>,
    buy_finger: bool,
    rng: u32,
    /// En main : arme à feu, couteau ou grenade ; et ce qui était en main avant (touche Q).
    sel: Sel,
    prev: Sel,
    /// Grenades portées, dans l'ordre de `Nade::ALL`.
    pub nades: [u8; 5],
    thrown: Vec<Thrown>,
    effects: Vec<Effect>,
    /// Aveuglement (s restantes, 0..3) et sa force au départ.
    pub blind: f32,
    /// Couteau : temps avant le prochain coup, avancement du geste (1 → 0), coup lourd.
    knife_cd: f32,
    swing: f32,
    heavy: bool,
    /// (v445) Regards des dernières images (horloge `aim_clock`, direction), pour le sens
    /// de l'entaille du couteau ; l'entaille qui attend la fin du geste.
    aim_clock: f32,
    aim_trail: std::collections::VecDeque<(f32, Vec3)>,
    pending_slash: Option<PendingSlash>,
    /// Geste du lancer de grenade (1 → 0).
    toss: f32,
    /// (v360) Grenade dégoupillée, tenue : quels boutons l'ont tenue (gauche, droit, les deux
    /// en même temps). Elle part quand on les lâche.
    nade_hold: Option<(bool, bool, bool)>,
    /// R8 : armement du chien en cours (s).
    r8: f32,
    /// Dégâts en fraction de point (feu, explosion) pas encore retirés.
    damage_acc: f32,
    /// Partie en ligne : argent et équipement venus de l'hôte (les grenades ne blessent
    /// alors que par l'hôte).
    pub online: Option<Online>,
    /// Achats demandés à l'hôte (partie en ligne).
    pub requests: Vec<u16>,
    /// (v177) Reventes demandées à l'hôte (codes d'article).
    pub sells: Vec<u16>,
    /// (v177) Achats de cette manche (revendables par clic droit dans le menu) et, en solo,
    /// l'arme qu'ils ont remplacée.
    bought: Vec<(u16, Option<Gun>)>,
    /// Grenades lancées à cette image : (type, position, vitesse), pour les autres joueurs.
    pub throws: Vec<(u8, Vec3, Vec3)>,
    /// Explosions de HE à cette image : (position, lanceur).
    pub blasts: Vec<(Vec3, u64)>,
    /// Armes lâchées à cette image (partie en ligne : elles vont au sol).
    pub dropped: Vec<u8>,
    /// (v474) La caméra de haut (`deathcam` : mort, personne de son équipe à regarder, la
    /// bombe posée) : ni viseur ni arme en main.
    pub overhead: bool,
}

impl Default for Fps {
    fn default() -> Self {
        Self::new()
    }
}

impl Fps {
    pub fn new() -> Self {
        Self {
            hp: MAX_HP,
            money: 0,
            primary: None,
            secondary: Some(Gun::new(weapons::STARTER)),
            use_primary: false,
            cooldown: 0.0,
            deploy: 0.0,
            reload: None,
            spray_n: 0,
            since_shot: 10.0,
            punch: (0.0, 0.0),
            still: 0.0,
            hold_fire: false,
            sounds: Vec::new(),
            shots: Vec::new(),
            hit_marker: (0.0, false),
            cur_spread: 0.0,
            scoped: 0,
            last_bought: None,
            tracers: Vec::new(),
            sparks: Vec::new(),
            embers: Vec::new(),
            traces: Default::default(),
            flashes: Vec::new(),
            flash: 0.0,
            kick: 0.0,
            left_fired: true,
            buy_open: false,
            buy_press: None,
            buy_finger: false,
            rng: 0x9e37_79b9,
            sel: Sel::Secondary,
            prev: Sel::Knife,
            nades: [0; 5],
            thrown: Vec::new(),
            effects: Vec::new(),
            blind: 0.0,
            knife_cd: 0.0,
            swing: 0.0,
            heavy: false,
            aim_clock: 0.0,
            aim_trail: std::collections::VecDeque::new(),
            pending_slash: None,
            toss: 0.0,
            nade_hold: None,
            r8: 0.0,
            damage_acc: 0.0,
            online: None,
            requests: Vec::new(),
            sells: Vec::new(),
            bought: Vec::new(),
            throws: Vec::new(),
            blasts: Vec::new(),
            dropped: Vec::new(),
            overhead: false,
        }
    }

    /// Partie en ligne : nouvelle manche. `reset` : mort ou changement de côté, on repart
    /// avec le pistolet de départ de son camp (Glock-18 pour les T, USP-S pour les CT).
    /// `clear` : vraie nouvelle manche, les grenades et fumées en cours disparaissent.
    pub fn new_round(&mut self, reset: bool, team: u8, clear: bool) {
        // (v177) Les achats de la manche d'avant ne se revendent plus.
        self.bought.clear();
        // Ce qui est dans le monde (grenades en vol, fumées, feu, traces) ne dépend pas de
        // soi : gardé quand on réapparaît seul (échauffement ; `respawn` n'y touche pas),
        // effacé à une nouvelle manche.
        if reset {
            self.respawn();
            let name = if team == minelib_net::game::T {
                "Glock-18"
            } else {
                "USP-S"
            };
            if let Some(i) = WEAPONS.iter().position(|w| w.name == name) {
                self.secondary = Some(Gun::new(i));
            }
            self.last_bought = None;
        } else {
            self.hp = MAX_HP;
            self.reload = None;
            self.scoped = 0;
            self.blind = 0.0;
            // Chargeurs pleins pour la nouvelle manche, comme dans CS.
            for g in [&mut self.primary, &mut self.secondary]
                .into_iter()
                .flatten()
            {
                g.mag = WEAPONS[g.def].magazine;
                g.reserve = WEAPONS[g.def].reserve;
            }
        }
        if clear {
            self.clear_world();
        }
    }

    /// (v249) « Fin du round : disparition » : le sang, les impacts de balles et les marques
    /// des grenades de la manche d'avant ; les grenades en vol, les fumées, le feu. (v372)
    /// RÈGLE DE VIENDAX : en partie lancée, c'est à la fin de la manche (quand on réapparaît)
    /// que les effets des équipements disparaissent ; hors partie, au bout de cinq minutes
    /// (`expire_traces`) ; jamais parce qu'un joueur meurt (`respawn`).
    pub fn clear_world(&mut self) {
        self.thrown.clear();
        self.effects.clear();
        self.embers.clear();
        self.sparks.clear();
        self.tracers.clear();
        self.traces.clear();
        self.pending_slash = None;
    }

    /// (v372) Hors d'une partie lancée : les traces des équipements (impacts de balles,
    /// entailles, suie, sol brûlé, sang) s'en vont `TRACES_LIFE_S` après leur naissance.
    pub fn expire_traces(&mut self) {
        self.traces.expire(TRACES_LIFE_S);
    }

    /// (v249) Traces sur les blocs, pour le rendu (`FrameParams::decals`).
    pub fn decals(&self) -> (&[minelib_render::Decal], u64, f32) {
        self.traces.list()
    }

    /// (v249) Le tir d'un autre joueur (ou d'un bot), parti de `origin` : ses impacts sur
    /// les blocs (les nôtres sont posés au moment du tir). Le même calcul que pour les
    /// dégâts : la balle traverse jusqu'à deux blocs de mur. Un coup de couteau : son
    /// entaille.
    pub fn shot_seen(&mut self, world: &World, weapon: u8, origin: Vec3, dirs: &[Vec3]) {
        let gun = (weapon as usize) < WEAPONS.len();
        for &dir in dirs.iter().take(16) {
            if !(dir.is_finite() && origin.is_finite()) || dir.length_squared() < 0.5 {
                continue;
            }
            if gun {
                for (at, n) in weapons::bullet_path(world, origin, dir, RANGE).impacts {
                    let matter = self.traces.hole(world, at, n);
                    self.debris(at, n, matter, 3);
                }
            } else if let Some(h) = raycast(world, origin.into(), dir.into(), 2.0) {
                let n = Vec3::new(h.normal[0] as f32, h.normal[1] as f32, h.normal[2] as f32);
                self.traces.slash(origin + dir * h.distance, n, None);
            }
        }
        if self.sparks.len() > 400 {
            let extra = self.sparks.len() - 400;
            self.sparks.drain(..extra);
        }
    }

    /// (v264) Éclats d'un impact de balle, selon la matière : étincelles sur le métal,
    /// poussière et éclats gris de la pierre, échardes du bois, éclats clairs du verre, mottes
    /// de terre. Ils partent de la surface (normale `n`), un peu en gerbe.
    fn debris(&mut self, at: Vec3, n: Vec3, matter: crate::traces::Matter, count: usize) {
        let (color, speed) = chip(matter);
        for _ in 0..count {
            let v = n * 2.0 + Vec3::new(self.random(), self.random(), self.random()) * 2.5;
            self.sparks.push((at + n * 0.02, v * speed, 0.0, color));
        }
    }

    /// (v372) Ce qu'une explosion en `at` projette : des éclats incandescents dans tous les
    /// sens (quelques-uns très vite, la plupart retombent près), et des morceaux du sol
    /// qu'elle a sous elle, de sa matière (terre, pierre, bois…).
    fn blast_debris(&mut self, world: &World, at: Vec3, kind: equip::BlastKind) {
        let scale = kind.scale();
        let (hot, chips) = match kind {
            equip::BlastKind::He => (46, 22),
            equip::BlastKind::Flash => (14, 0),
            equip::BlastKind::Bomb => (96, 50),
        };
        for _ in 0..hot {
            let d = Vec3::new(self.random(), self.random() * 0.8 + 0.25, self.random())
                .normalize_or(Vec3::Y);
            let u = self.random().abs();
            let speed = (5.0 + 19.0 * u * u) * scale.sqrt();
            let life = 0.28 + 0.9 * self.random().abs();
            let size = 0.02 + 0.02 * self.random().abs();
            self.embers.push(Ember {
                pos: at + d * (0.25 * scale),
                vel: d * speed,
                age: 0.0,
                life,
                color: SPARK,
                glows: true,
                size,
            });
        }
        let from = at + Vec3::Y * 0.1;
        let below = raycast(world, from.into(), Vec3::NEG_Y.into(), 1.5 * scale + 0.1);
        if let (true, Some(h)) = (chips > 0, below) {
            let ground = from - Vec3::Y * h.distance;
            let cell = (ground - Vec3::Y * 0.02).floor();
            let id = world.get(cell.x as i32, cell.y as i32, cell.z as i32);
            let key = &minelib_world::registry::registry().get(id).key;
            let (color, _) = chip(crate::traces::Matter::of_key(key));
            for _ in 0..chips {
                let d = Vec3::new(self.random(), 0.55 + 1.3 * self.random().abs(), self.random())
                    .normalize_or(Vec3::Y);
                let speed = (2.5 + 7.5 * self.random().abs()) * scale.sqrt();
                let spot = Vec3::new(self.random(), 0.0, self.random()) * (0.7 * scale);
                let life = 0.5 + 0.8 * self.random().abs();
                let size = 0.028 + 0.03 * self.random().abs();
                // Matière qui brille d'elle-même (le métal fait des étincelles) : un morceau
                // quand même, à la lumière du lieu.
                let dull = if color[0] > 1.5 { [0.45, 0.44, 0.42] } else { color };
                self.embers.push(Ember {
                    pos: ground + spot + Vec3::Y * 0.06,
                    vel: d * speed,
                    age: 0.0,
                    life,
                    color: dull,
                    glows: false,
                    size,
                });
            }
        }
        if self.embers.len() > MAX_EMBERS {
            let extra = self.embers.len() - MAX_EMBERS;
            self.embers.drain(..extra);
        }
    }

    /// (v372) Souffle d'une explosion à moins de `reach` blocs : la vue sursaute (de `deg`
    /// degrés au contact, bien moins de loin).
    fn blast_kick(&mut self, at: Vec3, eye: Vec3, reach: f32, deg: f32) {
        let d = (at - eye).length();
        if d < reach {
            let k = (1.0 - d / reach).powi(2);
            let side = self.random();
            self.punch.0 += deg * k;
            self.punch.1 += deg * 0.6 * k * side;
        }
    }

    /// (v372) Explosions en cours, pour le rendu (blast.wgsl) : avec la distance du sol sous
    /// chacune (la poussière qu'elle soulève).
    pub fn blasts(&self, world: &World) -> Vec<minelib_render::Blast> {
        self.effects
            .iter()
            .filter_map(|e| match e {
                Effect::Blast(p, age, kind) if *age >= 0.0 => {
                    let scale = kind.scale();
                    let from = *p + Vec3::Y * 0.1;
                    let ground = raycast(world, from.into(), Vec3::NEG_Y.into(), 1.2 * scale + 0.1)
                        .map_or(-1.0, |h| (h.distance - 0.1).max(0.0));
                    Some(minelib_render::Blast {
                        pos: p.to_array(),
                        scale,
                        age: *age,
                        seed: ((p.x * 12.9898 + p.y * 37.719 + p.z * 78.233).sin() * 43758.547)
                            .fract()
                            .abs(),
                        kind: match kind {
                            equip::BlastKind::He => minelib_render::BLAST_HE,
                            equip::BlastKind::Flash => minelib_render::BLAST_FLASH,
                            equip::BlastKind::Bomb => minelib_render::BLAST_BOMB,
                        },
                        ground,
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// (v372) Lumière des explosions sur ce qui les entoure : un éclair d'un quart de
    /// seconde (sans ombres : leur calcul ferait sauter une image, comme pour la foudre).
    pub fn blast_lights(&self, out: &mut Vec<minelib_render::DynLight>) {
        let mut n = 0u64;
        for e in &self.effects {
            let Effect::Blast(p, age, kind) = e else {
                continue;
            };
            let (len, color, intensity, range) = match kind {
                equip::BlastKind::He => (0.3, [1.0, 0.7, 0.36], 2.4, 13.0),
                equip::BlastKind::Flash => (0.16, [0.9, 0.95, 1.0], 3.2, 18.0),
                equip::BlastKind::Bomb => (0.55, [1.0, 0.68, 0.34], 3.4, 30.0),
            };
            if *age < 0.0 || *age >= len {
                continue;
            }
            out.push(minelib_render::DynLight {
                id: BLAST_LIGHT_ID + (n & 0xff),
                kind: minelib_render::DynKind::Point,
                pos: (*p + Vec3::Y * 0.5).to_array(),
                color,
                intensity: intensity * (1.0 - age / len).powi(2),
                range,
                shadows: false,
                beam: 0.0,
                ..Default::default()
            });
            n += 1;
        }
    }

    /// (v372) Essais : une grenade explose en `p` (variable MINELIB_EXPLOSION).
    pub fn spawn_test_blast(&mut self, p: Vec3, world: &World, eye: Vec3) {
        self.effects
            .push(Effect::Blast(p, 0.0, equip::BlastKind::He));
        self.traces.scorch(world, p, 2.4, 1.0);
        self.blast_debris(world, p, equip::BlastKind::He);
        self.blast_kick(p, eye, 10.0, 2.4);
        self.sound_at(Sfx::He, 0.0, p, eye);
    }

    /// (v372) Essais : les explosions restent à cet âge (captures d'essai de chaque moment :
    /// variable MINELIB_EXPLOSION_AGE).
    pub fn freeze_blasts(&mut self, age: f32) {
        for e in &mut self.effects {
            if let Effect::Blast(_, a, _) = e {
                *a = age;
            }
        }
    }

    /// (v372) Hors du mode FPS (construction, survie…) : ce qui est dans le monde continue
    /// (grenades en vol, fumigènes, feu, explosions, éclats, gouttes de sang), sans blesser
    /// ni aveugler (la vie de ces modes n'est pas celle du mode FPS). Avant, tout se figeait
    /// en quittant le mode FPS : une fumigène restait là pour toujours.
    pub fn tick_world(&mut self, dt: f32, world: &World, eye: Vec3) {
        if !(self.thrown.is_empty() && self.effects.is_empty()) {
            let keep = (self.hp, self.blind, self.damage_acc);
            self.tick_nades(dt, world, eye, 0.0, 0.0);
            (self.hp, self.blind, self.damage_acc) = keep;
            self.punch = (0.0, 0.0);
            self.blasts.clear();
            self.flashes.clear();
        }
        self.tick_effects(dt, world);
    }

    /// En ligne : ce que l'hôte dit que l'on porte. On s'y remet si on s'en est écarté
    /// (changement d'hôte, message perdu) ; les armes déjà bonnes gardent leurs balles.
    pub fn set_guns(&mut self, guns: (u8, u8), nades: [u8; 5]) {
        let fix = |slot: &mut Option<Gun>, want: u8| {
            let have = slot.map_or(255, |g| g.def as u8);
            if have != want {
                *slot = ((want as usize) < WEAPONS.len()).then(|| Gun::new(want as usize));
            }
        };
        fix(&mut self.primary, guns.0);
        fix(&mut self.secondary, guns.1);
        self.nades = nades;
        self.reload = None;
    }

    /// (v209) Spectateur : cette instance (pas celle du joueur) montre le joueur regardé
    /// comme si c'était soi : sa vie, son équipement, l'arme qu'il a en main (qui sort quand
    /// il en change), ses munitions et sa lunette quand on les connaît. Ses tirs :
    /// `mirror_fire`.
    pub fn mirror(&mut self, w: &Watched, dt: f32) {
        self.deploy = (self.deploy - dt).max(0.0);
        self.flash = (self.flash - dt).max(0.0);
        self.kick = (self.kick - dt * 6.0).max(0.0);
        self.swing = (self.swing - dt * 3.0).max(0.0);
        self.since_shot += dt;
        self.sounds.clear();
        self.hp = w.hp;
        self.online = Some(w.online);
        let fix = |slot: &mut Option<Gun>, want: u8| {
            let have = slot.map_or(255, |g| g.def as u8);
            if have != want {
                *slot = ((want as usize) < WEAPONS.len()).then(|| Gun::new(want as usize));
            }
        };
        if let Some((a, b)) = w.guns {
            fix(&mut self.primary, a);
            fix(&mut self.secondary, b);
        }
        if let Some(n) = w.nades {
            self.nades = n;
        }
        let code = w.weapon as u16;
        let nade = minelib_net::game::ITEM_NADE;
        let sel = if (w.weapon as usize) < WEAPONS.len() {
            // Arme pas encore connue dans ses emplacements (invité) : mise à sa place.
            let pistol = WEAPONS[w.weapon as usize].category == Category::Pistol;
            if pistol {
                fix(&mut self.secondary, w.weapon);
                Sel::Secondary
            } else {
                fix(&mut self.primary, w.weapon);
                Sel::Primary
            }
        } else if w.weapon == crate::cs::W_BOMB {
            Sel::Bomb
        } else if (nade..nade + 5).contains(&code) {
            let n = Nade::ALL[(code - nade) as usize];
            if w.nades.is_none() {
                self.nades[n.index()] = self.nades[n.index()].max(1);
            }
            Sel::Nade(n)
        } else {
            Sel::Knife
        };
        if sel != self.sel {
            self.prev = self.sel;
            self.sel = sel;
            self.deploy = DEPLOY_S;
            self.swing = 0.0;
            self.toss = 0.0;
        }
        match sel {
            Sel::Primary => self.use_primary = true,
            Sel::Secondary => self.use_primary = false,
            _ => {}
        }
        if let (Some((mag, reserve)), Some(g)) = (w.ammo, self.active_mut()) {
            g.mag = mag;
            g.reserve = reserve;
        }
        self.reload = w.reload;
        self.scoped = u8::from(
            w.scoped
                && self
                    .active()
                    .is_some_and(|g| !WEAPONS[g.def].scope.is_empty()),
        );
    }

    /// (v209) Spectateur : le joueur regardé vient de tirer (recul, flamme, geste du couteau).
    pub fn mirror_fire(&mut self) {
        match self.sel {
            Sel::Knife => {
                self.swing = 1.0;
                self.heavy = false;
            }
            Sel::Nade(_) => self.toss = 1.0,
            _ => {
                self.since_shot = 0.0;
                self.flash = 0.05;
                self.kick = 1.0;
                self.left_fired = !self.left_fired;
            }
        }
    }

    /// (v209) On prend la place d'un bot (partie solo) : ce qu'il tenait en main, et les
    /// munitions de ses armes (les armes elles-mêmes arrivent par `set_guns`).
    pub fn take_over(&mut self, held: u8, ammo: &[(u8, (u32, u32))]) {
        for g in [&mut self.primary, &mut self.secondary]
            .into_iter()
            .flatten()
        {
            if let Some((_, (mag, reserve))) = ammo.iter().find(|(w, _)| *w as usize == g.def) {
                g.mag = *mag;
                g.reserve = *reserve;
            }
        }
        let sel = match (self.primary, self.secondary) {
            (Some(p), _) if p.def == held as usize => Sel::Primary,
            (_, Some(s)) if s.def == held as usize => Sel::Secondary,
            _ => Sel::Knife,
        };
        // Comme une arme qu'on sort : pas de tir avant qu'elle soit prête.
        self.sel = Sel::Knife;
        self.select(sel);
        if sel == Sel::Knife {
            self.deploy = DEPLOY_S;
        }
        self.blind = 0.0;
        self.buy_open = false;
        self.hold_fire = true;
    }

    /// Objet acheté (accepté par l'hôte).
    pub fn give(&mut self, item: u16) {
        use minelib_net::game::ITEM_NADE;
        match item {
            n if (ITEM_NADE..ITEM_NADE + 5).contains(&n) => {
                self.buy_nade(Nade::ALL[(n - ITEM_NADE) as usize]);
            }
            w if (w as usize) < WEAPONS.len() => self.buy(w as usize),
            _ => {}
        }
    }

    /// Grenade lancée par un autre joueur (simulée ici aussi).
    pub fn add_thrown(&mut self, owner: u64, nade: u8, pos: Vec3, vel: Vec3) {
        if let Some((kind, voice)) = equip::nade_from_net(nade) {
            let mut t = Thrown::new(kind, pos, vel, owner);
            t.voice = voice;
            self.thrown.push(t);
        }
    }

    /// Garant indépendant (sans joueur) : avance les grenades de la partie (dégâts).
    pub fn simulate_nades(&mut self, dt: f32, world: &World) {
        if self.online.is_none() {
            self.online = Some(Online::default());
        }
        self.tick_nades(dt, world, Vec3::new(0.0, -1000.0, 0.0), 0.0, 0.0);
    }

    /// Cases en feu : (position, lanceur). (v372) Celles qui brûlent : pas les cases
    /// étouffées par une fumigène (l'hôte n'y blesse personne).
    pub fn fire_cells(&self) -> Vec<(Vec3, u64)> {
        self.effects
            .iter()
            .filter_map(|e| match e {
                Effect::Fire(cells, _, owner, heat) => {
                    Some(equip::lit_cells(cells, heat).map(|c| (c, *owner)))
                }
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Ce qu'on a en main, pour les autres joueurs : arme (indice dans `WEAPONS`), (v177)
    /// grenade (`ITEM_NADE` + type), bombe (`cs::W_BOMB`), sinon 255 (le couteau).
    pub fn held_weapon(&self) -> u8 {
        match self.sel {
            Sel::Nade(n) => Nade::ALL
                .iter()
                .position(|&k| k == n)
                .map_or(255, |k| minelib_net::game::ITEM_NADE as u8 + k as u8),
            Sel::Bomb => crate::cs::W_BOMB,
            _ => self.active().map_or(255, |g| g.def as u8),
        }
    }

    /// Vitesse permise par ce qu'on tient (unités de CS : couteau 250, grenade 245,
    /// sinon la vitesse de l'arme, plus lente à la lunette).
    pub fn carry(&self) -> u8 {
        match self.sel {
            Sel::Knife | Sel::Bomb => 250,
            Sel::Nade(_) => 245,
            _ => self
                .active()
                .map_or(250, |g| WEAPONS[g.def].speed(self.scoped > 0)),
        }
    }

    fn active(&self) -> Option<&Gun> {
        if !matches!(self.sel, Sel::Primary | Sel::Secondary) {
            return None;
        }
        if self.use_primary {
            self.primary.as_ref().or(self.secondary.as_ref())
        } else {
            self.secondary.as_ref().or(self.primary.as_ref())
        }
    }

    fn active_mut(&mut self) -> Option<&mut Gun> {
        if !matches!(self.sel, Sel::Primary | Sel::Secondary) {
            return None;
        }
        if self.use_primary && self.primary.is_some() {
            self.primary.as_mut()
        } else if self.secondary.is_some() {
            self.secondary.as_mut()
        } else {
            self.primary.as_mut()
        }
    }

    /// Souris libre (menu, pause) : le clic qui ramène en jeu ne doit pas tirer ; on
    /// attend qu'il soit relâché.
    pub fn block_fire(&mut self) {
        self.hold_fire = true;
    }

    /// Champ de vision imposé par la lunette, le cas échéant.
    pub fn scope_fov(&self) -> Option<f32> {
        let mag = self.scope_mag()?;
        let half = (crate::session::FOV.to_radians() / 2.0).tan() / mag;
        Some((2.0 * half.atan()).to_degrees())
    }

    /// Grossissement de la lunette en cours (×2, ×4), le cas échéant.
    pub fn scope_mag(&self) -> Option<f32> {
        let g = self.active()?;
        if self.reload.is_some() || self.scoped == 0 {
            return None;
        }
        WEAPONS[g.def].scope.get(self.scoped as usize - 1).copied()
    }

    /// Lunette de fusil de précision (cache noir) plutôt que viseur de fusil d'assaut.
    fn sniper_scope(&self) -> bool {
        self.active()
            .is_some_and(|g| WEAPONS[g.def].scope.len() > 1)
    }

    /// Prend l'arme principale (`true`) ou secondaire.
    /// Arme à prendre quand celle en main disparaît : principale, pistolet, sinon couteau.
    fn fallback(&mut self) {
        let sel = if self.primary.is_some() {
            Sel::Primary
        } else if self.secondary.is_some() {
            Sel::Secondary
        } else {
            Sel::Knife
        };
        if sel == Sel::Knife || self.sel != sel {
            self.select(sel);
        }
    }

    /// Met en main `sel` (s'il est porté) ; l'ancien choix devient la « dernière arme ».
    fn select(&mut self, sel: Sel) {
        let owned = match sel {
            Sel::Primary => self.primary.is_some(),
            Sel::Secondary => self.secondary.is_some(),
            Sel::Knife => true,
            Sel::Nade(n) => self.nades[n.index()] > 0,
            Sel::Bomb => self.has_bomb(),
        };
        if !owned || sel == self.sel {
            return;
        }
        self.prev = self.sel;
        self.sel = sel;
        // Arme sortie : son propre à chaque arme, et délai avant de pouvoir s'en servir.
        let sfx = match sel {
            Sel::Primary => self.primary.map(|g| Sfx::Draw(g.def)),
            Sel::Secondary => self.secondary.map(|g| Sfx::Draw(g.def)),
            Sel::Knife => Some(Sfx::DrawKnife),
            Sel::Nade(_) | Sel::Bomb => Some(Sfx::DrawNade),
        };
        if let Some(sfx) = sfx {
            self.sounds.push((sfx, 0.0, 1.0));
        }
        self.deploy = DEPLOY_S;
        match sel {
            Sel::Primary => self.use_primary = true,
            Sel::Secondary => self.use_primary = false,
            _ => {}
        }
        self.reload = None;
        self.scoped = 0;
        self.r8 = 0.0;
        self.swing = 0.0;
        self.toss = 0.0;
    }

    /// Tout ce qu'on porte, dans l'ordre de la molette : principale, pistolet, couteau,
    /// grenades.
    fn loadout(&self) -> Vec<Sel> {
        let mut v = Vec::new();
        if self.primary.is_some() {
            v.push(Sel::Primary);
        }
        if self.secondary.is_some() {
            v.push(Sel::Secondary);
        }
        v.push(Sel::Knife);
        for n in Nade::ALL {
            if self.nades[n.index()] > 0 {
                v.push(Sel::Nade(n));
            }
        }
        if self.has_bomb() {
            v.push(Sel::Bomb);
        }
        v
    }

    /// Porte-t-on la bombe (partie en ligne, selon l'hôte) ?
    pub fn has_bomb(&self) -> bool {
        self.online.is_some_and(|o| o.bomb)
    }

    /// La bombe est en main (le tir maintenu la pose, comme dans CS).
    pub fn holding_bomb(&self) -> bool {
        self.sel == Sel::Bomb
    }

    /// Molette : arme suivante (`+1`) ou précédente (`-1`).
    fn cycle(&mut self, step: i32) {
        let l = self.loadout();
        let i = l.iter().position(|s| *s == self.sel).unwrap_or(0) as i32;
        let n = l.len() as i32;
        self.select(l[((i + step) % n + n) as usize % n as usize]);
    }

    /// Touche 4 : grenade suivante parmi celles portées.
    fn next_nade(&mut self) {
        let start = match self.sel {
            Sel::Nade(n) => n.index() + 1,
            _ => 0,
        };
        for k in 0..5 {
            let n = Nade::ALL[(start + k) % 5];
            if self.nades[n.index()] > 0 {
                self.select(Sel::Nade(n));
                return;
            }
        }
    }

    /// Nombre total de grenades portées.
    pub fn nade_count(&self) -> u8 {
        self.nades.iter().sum()
    }

    /// Peut-on acheter cette grenade (limites de CS) ?
    pub fn can_buy_nade(&self, n: Nade) -> bool {
        self.nades[n.index()] < n.max() && self.nade_count() < equip::MAX_NADES
    }

    /// Achète une grenade (gratuite en solo) si les limites le permettent.
    pub fn buy_nade(&mut self, n: Nade) -> bool {
        if !self.can_buy_nade(n) {
            return false;
        }
        self.nades[n.index()] += 1;
        true
    }

    /// Achète l'arme `i` (gratuit en solo : le solde n'est pas débité) et la prend en main.
    pub fn buy(&mut self, i: usize) {
        let gun = Some(Gun::new(i));
        let primary = WEAPONS[i].primary();
        if primary {
            self.primary = gun;
        } else {
            self.secondary = gun;
        }
        let target = if primary {
            Sel::Primary
        } else {
            Sel::Secondary
        };
        if self.sel == target {
            self.use_primary = primary;
        } else {
            self.select(target);
        }
        self.reload = None;
        self.scoped = 0;
        self.kick = 0.0;
        self.last_bought = Some(i);
    }

    /// Mort ou nouvelle partie : vie pleine, pistolet de départ. (v372) RÈGLE DE VIENDAX :
    /// « si je meurs, les effets provoqués par les équipements d'un joueur doivent toujours
    /// être visibles » : ce qui est dans le monde (grenades en vol, fumigènes, feu,
    /// explosions, éclats, balles traçantes, traces sur les blocs) ne dépend pas de soi et
    /// reste. Avant, tout repartait de zéro : on ne voyait plus sa fumigène après une mort.
    pub fn respawn(&mut self) {
        let old = std::mem::take(self);
        self.money = old.money;
        self.last_bought = old.last_bought;
        self.thrown = old.thrown;
        self.effects = old.effects;
        self.embers = old.embers;
        self.sparks = old.sparks;
        self.tracers = old.tracers;
        self.traces = old.traces;
        self.flashes = old.flashes;
        self.rng = old.rng;
        // Les sons déjà partis (son propre cri, l'explosion qui l'a tué) se jouent.
        self.sounds = old.sounds;
    }

    /// Dégâts de chute façon FPS tactique : rien jusqu'à `safe` blocs, mortel vers 3 fois
    /// cette hauteur ; entre les deux, proportionnel à la vitesse d'impact.
    pub fn fall_damage(height: f32, safe: f32) -> u32 {
        if height <= safe {
            return 0;
        }
        let fatal = safe * 3.12;
        let k = (height.sqrt() - safe.sqrt()) / (fatal.sqrt() - safe.sqrt());
        // Dégâts divisés par 4 par rapport à la courbe de base.
        (k * MAX_HP as f32 * FALL_SCALE)
            .ceil()
            .clamp(0.0, MAX_HP as f32) as u32
    }

    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// Une image de jeu : tir, rechargement, recul, effets. `eye` / `yaw` / `pitch` : vue
    /// du joueur (sans le recul).
    pub fn update(
        &mut self,
        dt: f32,
        c: &Controls,
        world: &World,
        eye: Vec3,
        yaw: f32,
        pitch: f32,
    ) {
        // Peut devenir négatif : à faible nombre d'images par seconde, plusieurs balles
        // partent dans la même image et la cadence de l'arme est tenue.
        self.cooldown -= dt;
        self.deploy = (self.deploy - dt).max(0.0);
        self.since_shot += dt;
        if c.on_ground && c.speed < 0.05 {
            self.still += dt;
        } else {
            self.still = 0.0;
        }
        self.flash = (self.flash - dt).max(0.0);
        self.kick = (self.kick - dt * 6.0).max(0.0);
        self.track_aim(dt, yaw, pitch);
        match c.slot {
            Some(0) => self.select(Sel::Primary),
            Some(1) => self.select(Sel::Secondary),
            Some(2) => self.select(Sel::Knife),
            Some(3) => self.next_nade(),
            Some(4) => self.select(Sel::Bomb),
            _ => {}
        }
        // Bombe perdue (posée, lâchée, morte) alors qu'elle était en main.
        if self.sel == Sel::Bomb && !self.has_bomb() {
            self.fallback();
        }
        if let Some(n) = c.nade_key {
            self.select(Sel::Nade(n));
        }
        if c.last_weapon {
            let p = self.prev;
            self.select(p);
        }
        if c.next_weapon {
            self.cycle(1);
        }
        if c.wheel != 0 {
            self.cycle(c.wheel.signum());
        }
        // Grenades lancées, explosions, fumées, feu.
        self.tick_nades(dt, world, eye, yaw, pitch);
        // Clic qui a servi à acheter : rien ne part tant qu'il n'est pas relâché.
        if self.hold_fire && !c.trigger_down && !c.trigger_held {
            self.hold_fire = false;
        }
        // Arme en train de sortir : ni tir, ni coup, ni lancer, ni lunette, ni rechargement.
        let ready;
        let c = if self.deploy > 0.0 {
            ready = Controls {
                trigger_pressed: false,
                trigger_held: false,
                scope: false,
                reload: false,
                ..*c
            };
            &ready
        } else {
            c
        };
        // Lâcher (G) : l'arme en main, une grenade ou la bombe ; jamais le couteau.
        if c.drop {
            match self.sel {
                Sel::Primary | Sel::Secondary => {
                    let slot = if self.use_primary && self.primary.is_some() {
                        &mut self.primary
                    } else {
                        &mut self.secondary
                    };
                    if let Some(g) = slot.take() {
                        self.dropped.push(g.def as u8);
                        self.fallback();
                    }
                }
                Sel::Nade(n) => {
                    let i = n.index();
                    if self.nades[i] > 0 {
                        self.nades[i] -= 1;
                        self.dropped
                            .push(minelib_net::game::ITEM_NADE as u8 + i as u8);
                        if self.nades[i] == 0 {
                            self.fallback();
                        }
                    }
                }
                Sel::Bomb => {
                    if self.has_bomb() {
                        self.dropped.push(minelib_net::game::DROP_BOMB);
                        if let Some(o) = &mut self.online {
                            o.bomb = false;
                        }
                        self.fallback();
                    }
                }
                Sel::Knife => {}
            }
        }
        if !matches!(self.sel, Sel::Primary | Sel::Secondary) {
            self.cur_spread = 0.0;
        }
        // (v360) Plus de grenade en main : celle qu'on tenait n'est plus tenue.
        if !matches!(self.sel, Sel::Nade(_)) {
            self.nade_hold = None;
        }
        if self.sel == Sel::Bomb {
            return;
        }
        match self.sel {
            Sel::Knife => {
                self.knife(dt, c, world, eye, yaw, pitch);
                return;
            }
            Sel::Nade(n) => {
                self.nade(dt, c, n, eye, yaw, pitch);
                return;
            }
            _ => {}
        }
        if c.rebuy {
            if let Some(i) = self.last_bought {
                // En ligne, c'est l'hôte qui vend.
                if self.online.is_some() {
                    self.requests.push(i as u16);
                } else {
                    self.buy(i);
                }
            }
        }
        // Rechargement.
        if let Some(t) = &mut self.reload {
            *t -= dt;
            if *t <= 0.0 {
                self.reload = None;
                let mut again = None;
                if let Some(g) = self.active_mut() {
                    let def = &WEAPONS[g.def];
                    let need = def.magazine - g.mag;
                    // Fusils à pompe : une cartouche à la fois, tant qu'il en manque.
                    let n = if def.pellets > 1 { 1 } else { need }.min(g.reserve);
                    g.mag += n;
                    g.reserve -= n;
                    if def.pellets > 1 && g.mag < def.magazine && g.reserve > 0 {
                        again = Some(g.def);
                    }
                }
                match again {
                    Some(_) => {
                        self.reload = Some(SHELL_S);
                        self.sounds.push((Sfx::Shell, 0.0, 1.0));
                    }
                    None => self.sounds.push((Sfx::ReloadEnd, 0.0, 1.0)),
                }
            }
        }
        let Some(gun) = self.active().copied() else {
            return;
        };
        let def = &WEAPONS[gun.def];
        self.cur_spread = spread_deg(
            def,
            c.speed,
            c.on_ground,
            self.scope_mag().is_some(),
            self.still >= SETTLE_S,
        );
        if c.reload && self.reload.is_none() && gun.mag < def.magazine && gun.reserve > 0 {
            self.start_reload(gun.def);
        }
        // Clic droit : ×2, (×4), puis retour sans lunette.
        if c.scope && !def.scope.is_empty() {
            self.scoped = (self.scoped + 1) % (def.scope.len() as u8 + 1);
            let s = if self.scoped == 0 {
                Sfx::ScopeOut
            } else {
                Sfx::ScopeIn
            };
            self.sounds.push((s, 0.0, 1.0));
        }
        // Rafale finie : le motif repart du début, la vue revient doucement.
        if self.since_shot > def.interval() * 1.8 + 0.12 {
            self.spray_n = 0;
        }
        // La vue revient vite après un tir au coup par coup (AWP : on ne patiente pas tout le
        // temps du réarmement), plus doucement entre les balles d'une rafale.
        let back = (dt * if def.auto { 9.0 } else { 14.0 }).min(1.0);
        if self.since_shot > (def.interval() * 1.2).min(0.12) {
            self.punch.0 -= self.punch.0 * back;
            self.punch.1 -= self.punch.1 * back;
        }

        // R8 : le coup ne part qu'après l'armement du chien (bouton tenu R8_PRIME), et
        // repart de zéro si on relâche ; clic droit : coup immédiat, très imprécis.
        if def.name == "R8 Revolver" && self.reload.is_none() && gun.mag > 0 {
            if c.scope && !self.hold_fire && self.cooldown <= 0.0 {
                self.fire_with(c, world, eye, yaw, pitch, 5.0);
                self.cooldown = def.interval() * 0.6;
                return;
            }
            if c.trigger_held && !self.hold_fire && self.cooldown <= 0.0 {
                if self.r8 == 0.0 {
                    // Le chien se lève : déclic qui accompagne l'animation.
                    self.sounds.push((Sfx::Hammer, 0.0, 1.0));
                }
                self.r8 += dt;
                if self.r8 >= R8_PRIME {
                    self.r8 = 0.0;
                    self.fire(c, world, eye, yaw, pitch);
                    self.cooldown = def.interval();
                }
            } else {
                self.r8 = (self.r8 - dt * 2.0).max(0.0);
            }
            self.cooldown = self.cooldown.max(0.0);
            return;
        }
        let wants = !self.hold_fire
            && if def.auto {
                c.trigger_held
            } else {
                c.trigger_pressed
            };
        // Fusil à pompe : tirer interrompt le rechargement (s'il reste une cartouche).
        if wants && self.reload.is_some() && def.pellets > 1 && gun.mag > 0 {
            self.reload = None;
        }
        if !wants || self.reload.is_some() {
            self.cooldown = self.cooldown.max(0.0);
            return;
        }
        // Au plus quelques balles par image (si l'image a été très longue).
        let mut shots = 0;
        while self.cooldown <= 0.0 && shots < 8 {
            let mag = self.active().map_or(0, |g| g.mag);
            if mag == 0 {
                if self.active().is_some_and(|g| g.reserve > 0) {
                    self.start_reload(gun.def);
                } else if c.trigger_pressed {
                    self.sounds.push((Sfx::Dry, 0.0, 1.0));
                }
                self.cooldown = self.cooldown.max(0.0);
                return;
            }
            self.fire(c, world, eye, yaw, pitch);
            self.cooldown += def.interval();
            shots += 1;
            if !def.auto {
                break;
            }
        }
        self.cooldown = self.cooldown.max(-def.interval());
    }

    /// Début d'un rechargement : chargeur entier, ou première cartouche d'un fusil à pompe.
    fn start_reload(&mut self, def: usize) {
        let shotgun = WEAPONS[def].pellets > 1;
        self.reload = Some(if shotgun {
            SHELL_S
        } else {
            WEAPONS[def].reload_s
        });
        self.scoped = 0;
        let sfx = if shotgun {
            Sfx::Shell
        } else {
            Sfx::Reload(def)
        };
        self.sounds.push((sfx, 0.0, 1.0));
    }

    /// Un tir : munition, recul (motif), imprécision, balles traçantes, impacts.
    fn fire(&mut self, c: &Controls, world: &World, eye: Vec3, yaw: f32, pitch: f32) {
        self.fire_with(c, world, eye, yaw, pitch, 0.0);
    }

    /// Un tir avec `extra` degrés d'imprécision en plus (R8 au clic droit).
    fn fire_with(
        &mut self,
        c: &Controls,
        world: &World,
        eye: Vec3,
        yaw: f32,
        pitch: f32,
        extra: f32,
    ) {
        let Some(gun) = self.active().copied() else {
            return;
        };
        let def = &WEAPONS[gun.def];
        self.sounds.push((Sfx::Shot(gun.def), 0.0, 1.0));
        if crate::audio::cycles_after_shot(gun.def) {
            self.sounds.push((Sfx::Cycle, 0.35, 1.0));
        }
        if let Some(g) = self.active_mut() {
            g.mag -= 1;
        }
        self.since_shot = 0.0;
        self.flash = 0.05;
        self.kick = 1.0;
        self.left_fired = !self.left_fired;
        // Recul : la balle suit le motif ; la vue en montre environ la moitié.
        let (up, side) = def.spray(self.spray_n);
        self.spray_n += 1;
        let (nup, nside) = def.spray(self.spray_n);
        self.punch = (nup * 0.5, nside * 0.5);
        // Imprécision : comme dans CS, aucune pénalité jusqu'à 34 % de la vitesse de course
        // (marcher accroupi, s'arrêter avant de tirer) ; au-delà, le cône s'élargit avec la
        // vitesse, sans plafond (bunny hop : très imprécis). En l'air : ×2,5 en plus.
        let spread = spread_deg(
            def,
            c.speed,
            c.on_ground,
            self.scope_mag().is_some(),
            self.still >= SETTLE_S,
        ) + extra;
        let muzzle = self.muzzle_world(eye, yaw, pitch);
        let mut dirs = Vec::new();
        for _ in 0..def.pellets.max(1) {
            let r = spread.to_radians() * self.random().abs().sqrt();
            let a = self.random() * std::f32::consts::PI;
            let p = pitch + up.to_radians() + r * a.sin();
            let y = yaw + side.to_radians() + r * a.cos();
            let dir = Vec3::new(y.sin() * p.cos(), p.sin(), -y.cos() * p.cos());
            dirs.push(dir);
            // La balle traverse jusqu'à deux blocs de mur : impacts aux entrées, sorties et à
            // l'arrivée (même calcul que l'hôte pour les dégâts).
            let path = weapons::bullet_path(world, eye, dir, RANGE);
            let dist = path.end();
            let target = eye + dir * dist;
            // La balle creuse un tunnel dans les fumigènes qu'elle traverse.
            for e in &mut self.effects {
                if let Effect::Smoke(cloud) = e {
                    cloud.carve(eye, dir, dist);
                }
            }
            let tdir = (target - muzzle).normalize_or_zero();
            self.tracers.push(Tracer {
                from: muzzle,
                dir: tdir,
                dist: (target - muzzle).length(),
                travelled: 0.0,
            });
            for (at, n) in path.impacts {
                let matter = self.traces.hole(world, at, n);
                self.debris(at, n, matter, 5);
            }
        }
        self.shots.push((gun.def as u8, eye, dirs));
    }

    /// (v177) Explosion de la bombe en `pos` : une grosse boule de feu (plusieurs qui
    /// s'enchaînent) et son bruit, fort et entendu de loin.
    pub fn bomb_blast(&mut self, pos: Vec3, eye: Vec3, world: &World) {
        // (v249) Sa suie, sur tout ce qui l'entoure.
        self.traces.scorch(world, pos, 5.0, 1.0);
        // (v372) Une grosse explosion (voir blast.wgsl), et deux plus petites qui la suivent.
        self.effects
            .push(Effect::Blast(pos + Vec3::Y * 0.3, 0.0, equip::BlastKind::Bomb));
        for (dx, dy, dz, age) in [(2.4, 0.9, 0.8, -0.09), (-2.0, 1.4, -1.6, -0.17)] {
            self.effects.push(Effect::Blast(
                pos + Vec3::new(dx, dy, dz),
                age,
                equip::BlastKind::He,
            ));
        }
        self.blast_debris(world, pos, equip::BlastKind::Bomb);
        self.blast_kick(pos, eye, 26.0, 3.0);
        let d = (pos - eye).length();
        self.sounds
            .push((Sfx::BombBlast, 0.0, 1.0 / (1.0 + d / 40.0)));
    }

    /// Son venant de `pos` : plus faible avec la distance.
    fn sound_at(&mut self, sfx: Sfx, delay: f32, pos: Vec3, eye: Vec3) {
        let d = (pos - eye).length();
        // (v372) Une explosion se voit avant de s'entendre : son bruit met le temps du son à
        // venir (343 blocs par seconde) ; de loin, il n'en reste que le grondement sourd, qui
        // porte plus loin.
        let (sfx, delay, reach) = match sfx {
            Sfx::He if d > HE_FAR => (Sfx::HeFar, delay + d / SOUND_SPEED, 18.0),
            Sfx::He | Sfx::Flash | Sfx::BombBlast => (sfx, delay + d / SOUND_SPEED, 10.0),
            _ => (sfx, delay, 10.0),
        };
        self.sounds.push((sfx, delay, 1.0 / (1.0 + d / reach)));
    }

    /// Grenades lancées et effets : vol, déclenchement, dégâts et aveuglement du joueur.
    fn tick_nades(&mut self, dt: f32, world: &World, eye: Vec3, yaw: f32, pitch: f32) {
        let look = look_dir(yaw, pitch);
        let mut sounds = Vec::new();
        let mut hits = equip::Hits::default();
        let mut thrown = std::mem::take(&mut self.thrown);
        let mut effects = std::mem::take(&mut self.effects);
        let mut seed = self.rng;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let mut blasts = Vec::new();
        // (v249) Ce que chaque grenade laisse sur les blocs jusqu'à la fin de la manche.
        let mut marks = Vec::new();
        thrown.retain_mut(|t| {
            equip::step_thrown(t, world, dt, &mut sounds);
            if equip::detonates(t, world) {
                // Hasard propre à la grenade : même fumée chez tous les joueurs.
                let mut tseed = t.seed;
                let mut trnd = || {
                    tseed ^= tseed << 13;
                    tseed ^= tseed >> 17;
                    tseed ^= tseed << 5;
                    (tseed as f32 / u32::MAX as f32) * 2.0 - 1.0
                };
                equip::detonate(
                    t,
                    world,
                    eye,
                    look,
                    &mut effects,
                    &mut sounds,
                    &mut hits,
                    &mut trnd,
                );
                if t.kind == Nade::He {
                    blasts.push((t.pos, t.owner));
                }
                marks.push((t.kind, t.pos));
                false
            } else {
                true
            }
        });
        for (kind, at) in marks {
            match kind {
                // L'explosion : sa suie, large ; (v372) ses éclats, la secousse de la vue.
                Nade::He => {
                    self.traces.scorch(world, at, 2.4, 1.0);
                    self.blast_debris(world, at, equip::BlastKind::He);
                    self.blast_kick(at, eye, 10.0, 2.4);
                }
                // La flash : une petite marque.
                Nade::Flash => {
                    self.traces.scorch(world, at, 0.6, 0.7);
                    self.blast_debris(world, at, equip::BlastKind::Flash);
                }
                // Le molotov : le sol noircit sous le feu qui vient de prendre ((v372) pas
                // sous les cases étouffées par une fumigène : rien n'y brûle).
                Nade::Molotov => {
                    for e in &effects {
                        if let Effect::Fire(cells, age, _, heat) = e {
                            if *age == 0.0 {
                                let lit: Vec<Vec3> = equip::lit_cells(cells, heat).collect();
                                self.traces.burn(&lit);
                            }
                        }
                    }
                }
                Nade::Smoke | Nade::Decoy => {}
            }
        }
        let feet = eye - Vec3::Y * crate::player::EYE;
        equip::tick_effects(&mut effects, dt, feet, &mut sounds, &mut hits, &mut rnd);
        self.rng = seed;
        self.thrown = thrown;
        self.effects = effects;
        for (sfx, delay, pos) in sounds {
            self.sound_at(sfx, delay, pos, eye);
        }
        self.blasts.extend(blasts);
        // En ligne, les dégâts des grenades viennent de l'hôte.
        if self.online.is_some() {
            hits.damage = 0.0;
        }
        if hits.damage > 0.0 {
            self.damage_acc += hits.damage;
            let whole = self.damage_acc.floor();
            self.damage_acc -= whole;
            self.hp = self.hp.saturating_sub(whole as u32);
        }
        if hits.flash > 0.0 {
            self.blind = self.blind.max(hits.flash * equip::FLASH_BLIND);
        }
        // (v209) Pour la minimap : les flashs qui ont éclaté (aveuglement des coéquipiers).
        self.flashes.extend(hits.flashes);
        self.blind = (self.blind - dt).max(0.0);
    }

    /// (v445) Retient le regard de chaque image (un peu plus que `SLASH_BEFORE`) et pose
    /// l'entaille du couteau qui attendait la fin du geste, dans le sens du mouvement de la
    /// vue (`slash_along`) ; au hasard si la souris n'a presque pas bougé.
    fn track_aim(&mut self, dt: f32, yaw: f32, pitch: f32) {
        let look = look_dir(yaw, pitch);
        if !look.is_finite() {
            return;
        }
        self.aim_clock += dt.clamp(0.0, 0.25);
        self.aim_trail.push_back((self.aim_clock, look));
        while self
            .aim_trail
            .front()
            .is_some_and(|&(t, _)| t < self.aim_clock - 2.0 * SLASH_BEFORE)
        {
            self.aim_trail.pop_front();
        }
        if let Some(mut p) = self.pending_slash.take() {
            p.left -= dt;
            if p.left > 0.0 {
                self.pending_slash = Some(p);
            } else {
                self.land_slash(p, look);
            }
        }
    }

    /// (v445) Le regard d'il y a `SLASH_BEFORE` s (le plus ancien retenu, à défaut).
    fn aim_before(&self) -> Option<Vec3> {
        let since = self.aim_clock - SLASH_BEFORE;
        self.aim_trail
            .iter()
            .find(|&&(t, _)| t >= since)
            .or(self.aim_trail.front())
            .map(|&(_, look)| look)
    }

    /// (v445) L'entaille, ses étincelles : `to`, le regard à la fin du geste.
    fn land_slash(&mut self, p: PendingSlash, to: Vec3) {
        let along = slash_along(p.eye, p.at, p.n, p.from, to);
        self.traces.slash(p.at, p.n, along);
        for _ in 0..6 {
            let v = p.n * 1.5 + Vec3::new(self.random(), self.random(), self.random()) * 2.0;
            self.sparks.push((p.at + p.n * 0.02, v, 0.0, SPARK));
        }
    }

    /// Couteau : clic gauche coup rapide, clic droit coup lourd ; marque le bloc touché.
    /// (v445) L'entaille suit le mouvement de la souris pendant le coup (`track_aim`).
    fn knife(&mut self, dt: f32, c: &Controls, world: &World, eye: Vec3, yaw: f32, pitch: f32) {
        self.knife_cd -= dt;
        self.swing = (self.swing - dt / if self.heavy { 0.6 } else { 0.35 }).max(0.0);
        let light = !self.hold_fire && c.trigger_held && self.knife_cd <= 0.0;
        let heavy = !self.hold_fire && c.scope && self.knife_cd <= 0.0;
        if !(light || heavy) {
            return;
        }
        self.heavy = heavy;
        self.swing = 1.0;
        self.knife_cd = if heavy { 1.0 } else { 0.4 };
        let dir = look_dir(yaw, pitch);
        // En ligne : l'hôte juge si le coup touche quelqu'un.
        let code = if heavy {
            crate::netgame::KNIFE_HEAVY
        } else {
            crate::netgame::KNIFE_LIGHT
        };
        self.shots.push((code, eye, vec![dir]));
        match raycast(world, eye.into(), dir.into(), 2.0) {
            Some(h) => {
                let n = Vec3::new(h.normal[0] as f32, h.normal[1] as f32, h.normal[2] as f32);
                let p = eye + dir * h.distance;
                // (v445) L'entaille est posée à la fin du geste, dans le sens de la souris.
                if let Some(old) = self.pending_slash.take() {
                    self.land_slash(old, dir);
                }
                self.pending_slash = Some(PendingSlash {
                    left: SLASH_AFTER,
                    at: p,
                    n,
                    eye,
                    from: self.aim_before().unwrap_or(dir),
                });
                self.sounds.push((Sfx::KnifeHit, 0.12, 1.0));
            }
            None => self.sounds.push((Sfx::KnifeSwing, 0.0, 1.0)),
        }
    }

    /// Grenade en main : (v360) on la dégoupille en appuyant, elle part quand on lâche, comme
    /// dans Counter-Strike : tenue au clic gauche, fort ; au clic droit (lunette), 4 fois moins
    /// loin ; aux deux en même temps, 2 fois moins loin (`equip::THROW_*`).
    fn nade(&mut self, dt: f32, c: &Controls, kind: Nade, eye: Vec3, yaw: f32, pitch: f32) {
        self.toss = (self.toss - dt / 0.45).max(0.0);
        if self.toss > 0.0 || self.hold_fire {
            self.nade_hold = None;
            return;
        }
        let left = c.trigger_pressed || c.trigger_held;
        let right = c.scope || c.scope_held;
        match &mut self.nade_hold {
            None => {
                if c.trigger_pressed || c.scope {
                    self.nade_hold = Some((left, right, left && right));
                    self.sounds.push((Sfx::Pin, 0.0, 1.0));
                }
                return;
            }
            Some(h) => {
                h.0 |= left;
                h.1 |= right;
                h.2 |= left && right;
                if left || right {
                    return;
                }
            }
        }
        let Some((by_left, by_right, both)) = self.nade_hold.take() else {
            return;
        };
        let power = if both || (by_left && by_right) {
            equip::THROW_MID
        } else if by_right {
            equip::THROW_SHORT
        } else {
            equip::THROW_FULL
        };
        let look = look_dir(yaw, pitch);
        let right = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let pos = eye + look * 0.3 + right * 0.15 - Vec3::Y * 0.1;
        let vel = equip::throw_velocity(look, power, c.vel);
        let mut t = Thrown::new(kind, pos, vel, 0);
        // Le leurre imite l'arme principale du lanceur.
        if kind == Nade::Decoy {
            t.voice = self.primary.or(self.secondary).map(|g| g.def);
        }
        self.throws.push((equip::nade_net(kind, t.voice), pos, vel));
        self.thrown.push(t);
        self.sounds.push((Sfx::Throw, 0.0, 1.0));
        self.toss = 1.0;
        let i = kind.index();
        self.nades[i] -= 1;
        if self.nades[i] == 0 {
            // Plus de cette grenade : la suivante, sinon l'arme d'avant.
            self.sel = Sel::Knife;
            self.next_nade();
            if self.sel == Sel::Knife {
                let p = if self.primary.is_some() {
                    Sel::Primary
                } else {
                    Sel::Secondary
                };
                self.select(p);
            }
        }
    }

    /// Avance les balles et les étincelles (appelé à chaque image). (v249) Et les gouttes
    /// de sang : celle qui touche un bloc de `world` y laisse sa tache.
    pub fn tick_effects(&mut self, dt: f32, world: &World) {
        self.traces.tick(world, dt);
        for t in &mut self.tracers {
            t.travelled += BULLET_SPEED * dt;
        }
        self.tracers.retain(|t| t.travelled - TRACER_LEN < t.dist);
        for s in &mut self.sparks {
            s.2 += dt;
            s.1.y -= 12.0 * dt;
            s.0 += s.1 * dt;
        }
        self.sparks.retain(|s| s.2 < 0.35);
        // (v372) Éclats des explosions : pesanteur, air, un rebond amorti sur les blocs.
        let solid = |q: Vec3| {
            world
                .get(q.x.floor() as i32, q.y.floor() as i32, q.z.floor() as i32)
                .is_solid()
        };
        for e in &mut self.embers {
            e.age += dt;
            e.vel.y -= 14.0 * dt;
            e.vel *= (-1.5 * dt).exp();
            let next = e.pos + e.vel * dt;
            if !solid(next) {
                e.pos = next;
                continue;
            }
            // L'axe par lequel il entre dans le bloc renvoie l'éclat.
            let mut hit = false;
            for axis in 0..3 {
                let mut q = e.pos;
                q[axis] = next[axis];
                if solid(q) {
                    e.vel[axis] = -e.vel[axis] * 0.35;
                    hit = true;
                }
            }
            if !hit {
                e.vel = -e.vel * 0.3;
            }
            e.vel *= 0.6;
            e.life = e.life.min(e.age + 0.45);
        }
        self.embers.retain(|e| e.age < e.life);
    }

    /// En ligne : un autre joueur tire depuis `pos` (on l'entend, plus faible de loin).
    pub fn heard_shot(&mut self, weapon: u8, pos: Vec3, eye: Vec3) {
        let sfx = if (weapon as usize) < WEAPONS.len() {
            Sfx::Shot(weapon as usize)
        } else {
            Sfx::KnifeSwing
        };
        self.sound_at(sfx, 0.0, pos, eye);
    }

    /// En ligne : bruit d'un joueur en `pos` (`netgame::STEP_…` : pas, réception d'une
    /// chute, cri de douleur).
    pub fn heard_step(&mut self, pos: Vec3, eye: Vec3, kind: u8) {
        let d = (pos - eye).length();
        let sfx = match kind {
            crate::netgame::STEP_LAND => Sfx::Land,
            crate::netgame::STEP_PAIN => Sfx::Pain,
            crate::netgame::STEP_SPLASH => Sfx::Splash,
            crate::netgame::STEP_LADDER => Sfx::Ladder,
            _ => Sfx::Step,
        };
        // (v355) Jusqu'à rien à la portée des pas de Counter-Strike (en blocs arrondis).
        let g = 0.9 * crate::audio::distance_gain(d, crate::audio::HEAR_RANGE_FPS);
        if g > 0.0 {
            self.sounds.push((sfx, 0.0, g));
        }
    }

    /// En ligne : un joueur est touché en `at` (sang ; bruit du couteau dans la chair).
    /// (v249) `from` : d'où le coup est parti (le sang gicle dans son sens, et marque le mur
    /// ou le sol derrière le joueur touché : `traces::Traces::blood`).
    pub fn blood_at(&mut self, at: Vec3, from: Vec3, knife: bool, eye: Vec3, world: &World) {
        self.traces.blood(world, at, from, knife);
        if knife {
            self.sound_at(Sfx::KnifeFlesh, 0.0, at, eye);
        }
    }

    /// (v272) Du sang goutte d'une morsure (voir `Traces::bleed`).
    pub fn bleed(&mut self, at: Vec3, vel: Vec3, count: usize, spurt: bool) {
        self.traces.bleed(at, vel, count, spurt);
    }

    /// (v299) Des gouttes de ce liquide (voir `Traces::ooze`).
    pub fn ooze(
        &mut self,
        liquid: crate::corpse::Liquid,
        at: Vec3,
        vel: Vec3,
        count: usize,
        spurt: bool,
    ) {
        self.traces.ooze(liquid, at, vel, count, spurt);
    }

    /// (v272) Des gouttes de sang sont en vol (à dessiner : `world_fx`).
    pub fn has_drops(&self) -> bool {
        !self.traces.drops().is_empty()
    }

    /// Aveuglé par une flash (pour le fil des éliminations).
    pub fn is_blind(&self) -> bool {
        self.blind > 0.3
    }

    /// (v209) Blanc de flash (s) : l'écran est tout blanc à partir de 1.
    pub fn blind_amount(&self) -> f32 {
        self.blind
    }

    /// (v209) Flashs éclatées depuis le dernier appel (minimap).
    pub fn take_flashes(&mut self) -> Vec<Vec3> {
        std::mem::take(&mut self.flashes)
    }

    /// Fumées en cours : (centre, rayon).
    pub fn smoke_spheres(&self) -> Vec<(Vec3, f32)> {
        self.effects
            .iter()
            .filter_map(|e| match e {
                Effect::Smoke(c) => {
                    let size = c.bounds.1 - c.bounds.0;
                    Some(((c.bounds.0 + c.bounds.1) * 0.5, size.x.max(size.z) * 0.4))
                }
                _ => None,
            })
            .collect()
    }

    /// Position du bout du canon dans le monde (départ des balles traçantes).
    fn muzzle_world(&self, eye: Vec3, yaw: f32, pitch: f32) -> Vec3 {
        let Some(g) = self.active() else { return eye };
        let m = weapons::model(g.def);
        let cam = Mat4::from_rotation_y(-yaw) * Mat4::from_rotation_x(pitch);
        let local = self.gun_place(g.def) * m.muzzle.extend(1.0);
        eye + cam.transform_vector3(local.truncate())
    }

    /// Placement de l'arme dans le repère de la vue (droite, bas, devant).
    fn gun_place(&self, def: usize) -> Mat4 {
        self.gun_place_with(def, self.kick)
    }

    /// Place de l'arme avec un recul `kick` donné (0 : au repos).
    fn gun_place_with(&self, def: usize, kick: f32) -> Mat4 {
        let d = &WEAPONS[def];
        let reload = self
            .reload
            .map_or(0.0, |t| (t / d.reload_s).clamp(0.0, 1.0));
        let dip = (reload * std::f32::consts::PI).sin();
        let k = kick;
        let len = d.length;
        let scoped = self.scope_fov().is_some();
        // Arme en bas à droite, l'arrière à ~25 cm de l'œil, le canon vers le centre.
        let (x, y) = if scoped {
            (0.0, -0.08)
        } else {
            (0.2 + len * 0.04, -0.2 - len * 0.03)
        };
        // R8 : pendant l'armement, l'arme recule et pivote (le chien se lève), puis le coup
        // part d'un coup sec.
        let prime = (self.r8 / R8_PRIME).clamp(0.0, 1.0);
        Mat4::from_translation(Vec3::new(
            x,
            y - dip * 0.12,
            -(0.26 + len * 0.5) + k * 0.03 + prime * 0.04,
        )) * Mat4::from_rotation_x(k * 0.09 - dip * 0.6 + prime * 0.22)
            * Mat4::from_rotation_y(if scoped { 0.0 } else { 0.04 })
            * Mat4::from_rotation_z(-prime * 0.45)
    }

    /// Arme en main (triangles projetés), éclairée par `light` (couleur linéaire).
    pub fn viewmodel(&self, aspect: f32, light: [f32; 3]) -> Vec<VmVertex> {
        let mut out = Vec::new();
        // (v474) Vu de la caméra de haut : pas d'arme en main à l'écran.
        if self.overhead {
            return out;
        }
        // Arme qui sort : elle remonte du bas de l'écran en pivotant pendant `DEPLOY_S`.
        let k = (self.deploy / DEPLOY_S).clamp(0.0, 1.0);
        let k = k * k;
        let raise = Mat4::from_translation(Vec3::new(0.0, -0.22 * k, 0.04 * k))
            * Mat4::from_rotation_x(-0.9 * k);
        let proj =
            Mat4::perspective_infinite_reverse_rh(VIEW_FOV.to_radians(), aspect, 0.01) * raise;
        match self.sel {
            Sel::Knife => {
                // Couteau en bas à droite, lame vers l'avant ; geste : la lame balaie de
                // droite à gauche (coup rapide) ou part en avant (coup lourd).
                let t = 1.0 - self.swing;
                let arc = if self.swing > 0.0 {
                    (t * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                let m = if self.heavy {
                    Mat4::from_translation(Vec3::new(
                        0.16 - arc * 0.08,
                        -0.16 + arc * 0.04,
                        -0.3 - arc * 0.18,
                    )) * Mat4::from_rotation_x(-0.25 + arc * 0.3)
                } else {
                    Mat4::from_translation(Vec3::new(0.18 - arc * 0.2, -0.17 + arc * 0.05, -0.3))
                        * Mat4::from_rotation_y(0.35 + arc * 0.9)
                        * Mat4::from_rotation_z(-arc * 0.6)
                        * Mat4::from_rotation_x(-0.2)
                };
                draw_tris(&mut out, proj, m, &weapons::knife_model().tris, light);
                return out;
            }
            Sel::Nade(n) => {
                // Grenade dans la main ; au lancer, elle part vers l'avant et disparaît.
                if self.toss > 0.5 {
                    return out;
                }
                let up = self.toss * 2.0;
                let m = Mat4::from_translation(Vec3::new(0.17, -0.16 - up * 0.1, -0.28))
                    * Mat4::from_rotation_z(0.25);
                draw_tris(&mut out, proj, m, &equip::nade_model(n), light);
                return out;
            }
            Sel::Bomb => {
                // Bombe tenue devant soi, un peu inclinée, en bas à droite.
                let m = Mat4::from_translation(Vec3::new(0.14, -0.2, -0.34))
                    * Mat4::from_rotation_x(0.5)
                    * Mat4::from_rotation_y(-0.3);
                draw_tris(&mut out, proj, m, &equip::bomb_model(), light);
                return out;
            }
            _ => {}
        }
        let Some(g) = self.active() else { return out };
        // Lunette : l'arme disparaît (on regarde dans la lunette).
        if self.scope_fov().is_some() {
            return out;
        }
        let sun = Vec3::new(0.3, 0.9, 0.4).normalize();
        let model = weapons::model(g.def);
        // Dual Berettas : un pistolet dans chaque main, placés en miroir de part et
        // d'autre de l'écran ; ils tirent l'un après l'autre (recul et flamme du côté qui
        // vient de tirer). Le modèle porte les deux pistolets : le premier sert aux deux.
        let dual = WEAPONS[g.def].name == "Dual Berettas";
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let kick = |left: bool| {
            if !dual || left == self.left_fired {
                self.kick
            } else {
                0.0
            }
        };
        let right = self.gun_place_with(g.def, kick(false));
        let left = mirror * self.gun_place_with(g.def, kick(true)) * mirror;
        let one = if dual {
            model.tris.len() / 2
        } else {
            model.tris.len()
        };
        let places: &[Mat4] = if dual { &[right, left] } else { &[right] };
        for &m in places {
            let mvp = proj * m;
            for t in &model.tris[..one] {
                let n = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalize_or_zero();
                let n = m.transform_vector3(n);
                let shade = 0.45 + 0.55 * n.dot(sun).abs();
                // Couleurs très sombres du pack (métal noir) : un peu relevées pour rester
                // lisibles.
                let c = t.color.map(|v| (v * 2.2 + 0.015) * shade);
                for p in t.p {
                    out.push(VmVertex {
                        clip: (mvp * p.extend(1.0)).to_array(),
                        uv: [0.0, 0.0],
                        layer: NO_TEXTURE,
                        _pad: 0,
                        color: [c[0] * light[0], c[1] * light[1], c[2] * light[2], 1.0],
                    });
                }
            }
        }
        // Flamme du canon, juste après un tir (du côté qui a tiré).
        if self.flash > 0.0 {
            let m = if dual && self.left_fired { left } else { right };
            let tip = m.transform_point3(model.muzzle);
            // Étoile de deux carrés croisés, jaune orangé.
            let s = 0.018 + 0.012 * (self.flash / 0.05);
            let c = [2.4, 1.5, 0.4, 1.0];
            let d = std::f32::consts::FRAC_1_SQRT_2;
            quad(&mut out, proj, tip, Vec3::X * s, Vec3::Y * s, c);
            quad(
                &mut out,
                proj,
                tip,
                Vec3::new(d, d, 0.0) * s * 1.4,
                Vec3::new(-d, d, 0.0) * s * 0.5,
                c,
            );
        }
        out
    }

    /// Balles traçantes, étincelles et impacts (dans le monde) : triangles projetés avec la
    /// caméra du jeu. Les impacts cachés par un bloc (vérifié par un rayon) ne sont pas dessinés.
    /// `daylight` : 0 la nuit, 1 le jour (la fumée est éclairée comme la scène).
    pub fn world_fx(
        &self,
        view_proj: Mat4,
        eye: Vec3,
        world: &World,
        daylight: f32,
    ) -> Vec<VmVertex> {
        let mut out = Vec::new();
        let cam_right = |p: Vec3, d: Vec3| d.cross(p - eye).normalize_or_zero();
        for t in &self.tracers {
            let head = t.travelled.min(t.dist);
            let tail = (t.travelled - TRACER_LEN).max(0.0);
            if head <= tail {
                continue;
            }
            let a = t.from + t.dir * tail;
            let b = t.from + t.dir * head;
            let w = cam_right((a + b) * 0.5, t.dir) * 0.012;
            push_tri(
                &mut out,
                view_proj,
                [a - w, b - w, b + w],
                [3.0, 2.4, 1.2, 1.0],
            );
            push_tri(
                &mut out,
                view_proj,
                [b + w, a + w, a - w],
                [3.0, 2.4, 1.2, 1.0],
            );
        }
        // (v249) Gouttes de sang en vol : une larme étirée par sa vitesse (la bruine : un
        // point qui s'efface), à la lumière du lieu ; cachées derrière un bloc.
        let lit = 0.22 + 0.78 * daylight.clamp(0.0, 1.0);
        let red = [0.42 * lit, 0.012 * lit, 0.012 * lit, 1.0];
        for b in self.traces.drops() {
            let to = b.pos - eye;
            let dist = to.length();
            if dist > 60.0
                || (dist > 0.4
                    && raycast_view(world, eye.into(), (to / dist).into(), dist - 0.1).is_some())
            {
                continue;
            }
            // Cachée par une fumigène (derrière ou dedans).
            if self
                .effects
                .iter()
                .any(|e| matches!(e, Effect::Smoke(c) if c.hides(eye, b.pos)))
            {
                continue;
            }
            let s = b.size * b.fade();
            let d = b.vel.normalize_or(Vec3::NEG_Y);
            let w = cam_right(b.pos, d) * s;
            let tail = b.pos - d * (s * 1.5 + (b.vel.length() * 0.012).min(0.10));
            // (v299) De la couleur de son liquide : le sang, la gelée pâle de L'Évidé, le
            // violet de ses veines.
            let color = match b.liquid {
                crate::corpse::Liquid::Blood => red,
                crate::corpse::Liquid::Jelly => [0.80 * lit, 0.77 * lit, 0.62 * lit, 1.0],
                crate::corpse::Liquid::Vein => [0.10 * lit, 0.035 * lit, 0.17 * lit, 1.0],
            };
            push_tri(&mut out, view_proj, [tail, b.pos - w, b.pos + w], color);
            push_tri(&mut out, view_proj, [b.pos - w, b.pos + d * s * 0.8, b.pos + w], color);
        }
        for (p, v, age, c) in &self.sparks {
            let s = 0.025 * (1.0 - age / 0.35);
            let d = v.normalize_or_zero();
            let w = cam_right(*p, d) * s;
            // (v264) Une étincelle brille d'elle-même, étirée par sa vitesse ; un éclat de
            // pierre, de bois ou de verre est à la lumière du lieu, plus trapu.
            let glows = c[0] > 1.5;
            let k = if glows { 1.0 } else { lit };
            let tail = *p - d * s * if glows { 3.0 } else { 1.6 };
            push_tri(
                &mut out,
                view_proj,
                [tail, *p - w, *p + w],
                [c[0] * k, c[1] * k, c[2] * k, 1.0],
            );
        }
        // (v372) Éclats des explosions : les incandescents brillent et s'étirent dans le sens
        // de leur vol, en refroidissant (blanc-jaune, orange, rouge sombre) ; les morceaux du
        // sol sont à la lumière du lieu. Cachés derrière un bloc.
        for e in &self.embers {
            let to = e.pos - eye;
            let dist = to.length();
            if dist > 90.0
                || (dist > 0.4
                    && raycast_view(world, eye.into(), (to / dist).into(), dist - 0.1).is_some())
            {
                continue;
            }
            let k = (1.0 - e.age / e.life).clamp(0.0, 1.0);
            let d = e.vel.normalize_or(Vec3::NEG_Y);
            let (s, tail, color) = if e.glows {
                // Refroidit : le vert et le bleu tombent avant le rouge.
                let c = [e.color[0] * k.sqrt(), e.color[1] * k, e.color[2] * k * k];
                (
                    e.size * (0.4 + 0.6 * k),
                    e.size * 2.0 + (e.vel.length() * 0.018).min(0.5),
                    c,
                )
            } else {
                (e.size * k.sqrt(), e.size * 1.6, e.color.map(|v| v * lit))
            };
            let w = cam_right(e.pos, d) * s;
            push_tri(
                &mut out,
                view_proj,
                [e.pos - d * tail, e.pos - w, e.pos + w],
                [color[0], color[1], color[2], 1.0],
            );
            push_tri(
                &mut out,
                view_proj,
                [e.pos - w, e.pos + d * s, e.pos + w],
                [color[0], color[1], color[2], 1.0],
            );
        }
        // Grenades en vol.
        for t in &self.thrown {
            let spin = Mat4::from_rotation_x(t.age * 9.0) * Mat4::from_rotation_y(t.age * 5.0);
            let m = Mat4::from_translation(t.pos) * spin;
            for tri in equip::nade_model(t.kind) {
                let c = tri.color.map(|v| v * 2.0 + 0.02);
                push_tri(
                    &mut out,
                    view_proj,
                    tri.p.map(|p| m.transform_point3(p)),
                    [c[0], c[1], c[2], 1.0],
                );
            }
        }
        for e in &self.effects {
            match e {
                // (v372) Explosion : dessinée en volume par la carte graphique (voir
                // `blasts`, blast.wgsl) ; ses éclats sont dessinés plus haut (`embers`).
                Effect::Blast(..) => {}
                // Fumigène : dessinée en volume par la carte graphique (voir `smokes`).
                Effect::Smoke(_) => {}
                // (v216) Feu du molotov : dessiné par la carte graphique (voir `flames`).
                Effect::Fire(..) => {}
                // (v360) « Je ne vois pas un leurre quand il fait du bruit » : il reste là où il
                // s'est posé, couché, tant qu'il joue.
                Effect::Decoy(p, ..) => {
                    let m = Mat4::from_translation(*p)
                        * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
                    for tri in equip::nade_model(Nade::Decoy) {
                        let c = tri.color.map(|v| v * 2.0 + 0.02);
                        push_tri(
                            &mut out,
                            view_proj,
                            tri.p.map(|q| m.transform_point3(q)),
                            [c[0], c[1], c[2], 1.0],
                        );
                    }
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ interface

    /// Vie, munitions, solde ; menu d'achat s'il est ouvert.
    /// `debug` : écran F3 affiché (il passe par-dessus le solde, qui n'est pas dessiné).
    /// (v491) `doigt` : les commandes tactiles sont en service (l'équipement est la barre du
    /// bas, dont on touche les cases) ; sa valeur : la hauteur prise en haut par la minimap,
    /// que le jeu y range au doigt (l'argent passe dessous), et (v518) si l'argent se met à
    /// droite (un gaucher : ses boutons sont en haut à gauche, la minimap reste à droite).
    pub fn hud(
        &self,
        ui: &mut Ui,
        size: (f32, f32),
        cursor: Option<(f32, f32)>,
        debug: bool,
        doigt: Option<(f32, bool)>,
    ) {
        let s = crate::menu::echelle_jeu(size.1);
        let col = |c: [u8; 3], a: f32| {
            let l = |v: u8| (v as f32 / 255.0).powf(2.2);
            [l(c[0]), l(c[1]), l(c[2]), a]
        };
        // (v491) Rien sous l'encoche, les coins arrondis ni le trait du bas d'un téléphone :
        // tout ce qui est aux bords se range dans les bords sûrs (zéro sur PC).
        let [bl, bt, br, bb] = minelib_platform::safe_insets();
        // Vie : en bas à gauche, « 100 » et une barre.
        let (x, y) = (bl + 8.0 * s, size.1 - bb - 22.0 * s);
        ui.rect(
            x - 2.0 * s,
            y - 2.0 * s,
            88.0 * s,
            18.0 * s,
            [0.0, 0.0, 0.0, 0.45],
        );
        let hpc = if self.hp > 50 {
            [235, 235, 225]
        } else if self.hp > 20 {
            [240, 200, 80]
        } else {
            [240, 70, 60]
        };
        ui.text(x, y, s * 1.5, col(hpc, 1.0), format!("{}", self.hp));
        let bw = 40.0 * s;
        ui.rect(
            x + 42.0 * s,
            y + 4.0 * s,
            bw,
            5.0 * s,
            [0.05, 0.05, 0.05, 0.8],
        );
        ui.rect(
            x + 42.0 * s,
            y + 4.0 * s,
            bw * self.hp as f32 / MAX_HP as f32,
            5.0 * s,
            col(hpc, 1.0),
        );
        // Couteau, grenade : nom en bas à droite ; grenades portées au-dessus.
        let held = match self.sel {
            Sel::Knife => Some("Couteau".to_string()),
            Sel::Nade(n) => Some(format!("{}   x{}", n.name(), self.nades[n.index()])),
            Sel::Bomb => Some("Bombe".to_string()),
            _ => None,
        };
        if let Some(t) = held {
            let w = Ui::text_width(&t, s * 1.5);
            ui.rect(
                size.0 - br - w - 12.0 * s,
                y - 2.0 * s,
                w + 8.0 * s,
                18.0 * s,
                [0.0, 0.0, 0.0, 0.45],
            );
            ui.text(
                size.0 - br - w - 8.0 * s,
                y,
                s * 1.5,
                col([235, 235, 225], 1.0),
                t,
            );
        }
        // Équipement porté, en petit en bas à droite (comme CS) : modèles 3D, celui en main
        // en surbrillance, numéro de l'emplacement ; grenades sur une même ligne.
        // (v491) Au doigt : une barre en bas, dont on touche les cases (`loadout_bar`).
        if doigt.is_some() {
            self.draw_loadout_bar(ui, size, &col);
        } else {
            self.draw_loadout(ui, size, s, y - 6.0 * s, &col);
        }
        // Munitions : en bas à droite.
        if let Some(g) = self.active() {
            let d = &WEAPONS[g.def];
            let t = if self.reload.is_some() {
                format!("{}   recharge...", d.name)
            } else {
                format!("{}   {} / {}", d.name, g.mag, g.reserve)
            };
            let w = Ui::text_width(&t, s * 1.5);
            ui.rect(
                size.0 - br - w - 12.0 * s,
                y - 2.0 * s,
                w + 8.0 * s,
                18.0 * s,
                [0.0, 0.0, 0.0, 0.45],
            );
            let c = if g.mag == 0 {
                [240, 70, 60]
            } else {
                [235, 235, 225]
            };
            ui.text(size.0 - br - w - 8.0 * s, y, s * 1.5, col(c, 1.0), t);
        }
        self.draw_crosshair(ui, size, s);
        // R8 : armement du chien, petits points qui s'allument autour du viseur.
        if self.r8 > 0.0 {
            let k = (self.r8 / R8_PRIME).clamp(0.0, 1.0);
            let (cx, cy) = (size.0 / 2.0, size.1 / 2.0);
            let n = 12;
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                let on = (i as f32) < k * n as f32;
                let r = 12.0 * s;
                let c = if on {
                    [1.0, 0.75, 0.2, 0.95]
                } else {
                    [0.0, 0.0, 0.0, 0.35]
                };
                ui.rect(
                    cx + a.cos() * r - s,
                    cy + a.sin() * r - s,
                    2.0 * s,
                    2.0 * s,
                    c,
                );
            }
        }
        // Solde : en haut à gauche (sous l'écran F3 quand il est ouvert). (v518) Au doigt, chez
        // un gaucher : à droite, sous la minimap.
        if !debug {
            let solde = format!("{} $", self.online.map_or(self.money, |o| o.money));
            let x = match doigt {
                Some((_, true)) => size.0 - br - 8.0 * s - Ui::text_width(&solde, s * 1.5),
                _ => bl + 8.0 * s,
            };
            ui.text(
                x,
                bt + 8.0 * s + doigt.map_or(0.0, |d| d.0),
                s * 1.5,
                col([120, 220, 120], 1.0),
                solde,
            );
        }
        // Gilet (et casque), kit : à côté de la vie.
        if let Some(o) = self.online {
            let mut t = String::new();
            if o.armor > 0 {
                t += &format!(
                    "Gilet {}{}",
                    o.armor,
                    if o.helmet { " + casque" } else { "" }
                );
            }
            if o.kit {
                if !t.is_empty() {
                    t += "   ";
                }
                t += "Kit";
            }
            if !t.is_empty() {
                ui.text(
                    bl + 8.0 * s,
                    size.1 - bb - 32.0 * s,
                    s,
                    col([150, 190, 235], 1.0),
                    t,
                );
            }
        }
        // Viseur de fusil d'assaut (AUG, SG 553) : cercle assombri autour, point rouge.
        if self.scope_mag().is_some() && !self.sniper_scope() {
            let r = size.1 * 0.36;
            let (cx, cy) = (size.0 / 2.0, size.1 / 2.0);
            let shade = [0.0, 0.0, 0.0, 0.55];
            ui.rect(0.0, 0.0, cx - r, size.1, shade);
            ui.rect(cx + r, 0.0, size.0 - cx - r, size.1, shade);
            let steps = 40;
            for i in 0..steps {
                let y0 = cy - r + 2.0 * r * i as f32 / steps as f32;
                let y1 = y0 + 2.0 * r / steps as f32;
                let ym = ((y0 + y1) / 2.0 - cy) / r;
                let half = r * (1.0 - ym * ym).max(0.0).sqrt();
                ui.rect(cx - r, y0, r - half, y1 - y0, shade);
                ui.rect(cx + half, y0, r - half, y1 - y0, shade);
            }
            ui.rect(0.0, 0.0, size.0, cy - r, shade);
            ui.rect(0.0, cy + r, size.0, size.1 - cy - r, shade);
            ui.rect(cx - s, cy - s, 2.0 * s, 2.0 * s, [0.9, 0.05, 0.05, 1.0]);
        }
        // Lunette de précision : cache noir autour d'un cercle (approché par des bandes).
        if self.scope_mag().is_some() && self.sniper_scope() {
            let r = size.1 * 0.46;
            let (cx, cy) = (size.0 / 2.0, size.1 / 2.0);
            ui.rect(0.0, 0.0, cx - r, size.1, [0.0, 0.0, 0.0, 1.0]);
            ui.rect(cx + r, 0.0, size.0 - cx - r, size.1, [0.0, 0.0, 0.0, 1.0]);
            // Bandes noires au-dessus et en dessous du cercle.
            ui.rect(cx - r, 0.0, 2.0 * r, cy - r + 1.0, [0.0, 0.0, 0.0, 1.0]);
            ui.rect(
                cx - r,
                cy + r - 1.0,
                2.0 * r,
                size.1 - cy - r + 1.0,
                [0.0, 0.0, 0.0, 1.0],
            );
            // Bandes de 2 pixels ; chacune s'arrête au bord du cercle le plus proche du
            // centre de la bande vers l'extérieur (aucun trou dans les coins).
            let steps = (r.ceil() as usize).max(48);
            for i in 0..steps {
                let y0 = cy - r + 2.0 * r * i as f32 / steps as f32;
                let y1 = y0 + 2.0 * r / steps as f32;
                let ym = ((y0 - cy).abs().max((y1 - cy).abs()) / r).min(1.0);
                let half = r * (1.0 - ym * ym).max(0.0).sqrt();
                ui.rect(cx - r, y0, r - half, y1 - y0, [0.0, 0.0, 0.0, 1.0]);
                ui.rect(cx + half, y0, r - half, y1 - y0, [0.0, 0.0, 0.0, 1.0]);
            }
            ui.rect(0.0, cy - 0.5 * s, size.0, s, [0.0, 0.0, 0.0, 1.0]);
            ui.rect(cx - 0.5 * s, 0.0, s, size.1, [0.0, 0.0, 0.0, 1.0]);
        }
        if self.buy_open {
            self.draw_buy(ui, size, cursor, s, &col);
        }
    }

    /// (v491) L'équipement porté, rangée par rangée (1 : arme principale, 2 : secondaire, 3 :
    /// couteau, 4 : les grenades, 5 : la bombe), chacun avec son modèle : pour la liste de
    /// droite (`draw_loadout`) et pour la barre des armes des commandes tactiles
    /// (`loadout_bar`).
    fn loadout_rows(&self) -> Vec<(String, Vec<LoadoutIcon>)> {
        let mut rows: Vec<(String, Vec<LoadoutIcon>)> = Vec::new();
        if let Some(g) = self.primary {
            rows.push((
                "1".into(),
                vec![(Sel::Primary, weapons::model(g.def).tris.clone())],
            ));
        }
        if let Some(g) = self.secondary {
            rows.push((
                "2".into(),
                vec![(Sel::Secondary, weapons::model(g.def).tris.clone())],
            ));
        }
        rows.push((
            "3".into(),
            vec![(Sel::Knife, weapons::knife_model().tris.clone())],
        ));
        // Une icône par type de grenade (les 2 flashs sont empilées : « x2 »).
        let nades: Vec<LoadoutIcon> = Nade::ALL
            .into_iter()
            .filter(|n| self.nades[n.index()] > 0)
            .map(|n| (Sel::Nade(n), equip::nade_model(n)))
            .collect();
        if !nades.is_empty() {
            rows.push(("4".into(), nades));
        }
        // (v179) La bombe, quand on la porte : une arme de plus (touche 5), avec son icône
        // (couchée dans la longueur, le clavier et le voyant vers nous).
        if self.has_bomb() {
            let turn = Mat4::from_cols(
                glam::Vec4::NEG_Z,
                glam::Vec4::X,
                glam::Vec4::NEG_Y,
                glam::Vec4::W,
            );
            let bomb = equip::bomb_model()
                .into_iter()
                .map(|t| weapons::Tri {
                    p: t.p.map(|p| turn.transform_point3(p)),
                    ..t
                })
                .collect();
            rows.push(("5".into(), vec![(Sel::Bomb, bomb)]));
        }
        rows
    }

    /// (v491) Au doigt, l'équipement est une barre en bas de l'écran, comme la barre d'objets
    /// de la construction : une case par arme et par grenade, qu'on touche pour la prendre
    /// (« tout doit fonctionner comme sur PC » : les touches 1 à 5). Ses cases : ce qu'elles
    /// portent et leur rectangle (x, y, côté, côté), à droite de la vie, dans les bords sûrs.
    /// `dp` : pixels par dp (des cases de 7 mm).
    fn loadout_bar(&self, size: (f32, f32), dp: f32) -> Vec<(Sel, [f32; 4])> {
        let s = crate::menu::echelle_jeu(size.1);
        let b = minelib_platform::safe_insets();
        let (case, gap) = (44.0 * dp, 4.0 * dp);
        let x = b[0] + 8.0 * s + 88.0 * s + 12.0 * dp;
        let y = size.1 - b[3] - case - 6.0 * dp;
        // (L'ordre de `loadout`, qui est celui de `loadout_rows`.)
        self.loadout()
            .into_iter()
            .enumerate()
            .map(|(i, sel)| (sel, [x + i as f32 * (case + gap), y, case, case]))
            .collect()
    }

    /// (v491) Les cases de la barre des armes et l'action de chacune, pour les commandes
    /// tactiles (`tactile::Zone`).
    pub fn loadout_zones(&self, size: (f32, f32)) -> Vec<([f32; 4], crate::keys::Action)> {
        use crate::keys::Action;
        self.loadout_bar(size, minelib_platform::density())
            .into_iter()
            .map(|(sel, r)| {
                let a = match sel {
                    Sel::Primary => Action::FpsPrimary,
                    Sel::Secondary => Action::FpsSecondary,
                    Sel::Knife => Action::FpsKnife,
                    Sel::Bomb => Action::FpsBomb,
                    Sel::Nade(Nade::He) => Action::FpsHe,
                    Sel::Nade(Nade::Flash) => Action::FpsFlash,
                    Sel::Nade(Nade::Smoke) => Action::FpsSmoke,
                    Sel::Nade(Nade::Decoy) => Action::FpsDecoy,
                    Sel::Nade(Nade::Molotov) => Action::FpsMolotov,
                };
                (r, a)
            })
            .collect()
    }

    /// (v491) Dessine la barre des armes des commandes tactiles (`loadout_bar`).
    fn draw_loadout_bar(
        &self,
        ui: &mut Ui,
        size: (f32, f32),
        col: &dyn Fn([u8; 3], f32) -> [f32; 4],
    ) {
        let dp = minelib_platform::density();
        let ts = (dp * 0.8).floor().max(1.0);
        let cases = self.loadout_bar(size, dp);
        let icones = self.loadout_rows().into_iter().flat_map(|(num, items)| {
            items
                .into_iter()
                .map(move |(sel, tris)| (sel, num.clone(), tris))
        });
        for ((sel, num, tris), (_, [x, y, w, h])) in icones.zip(cases) {
            let active = sel == self.sel;
            ui.rect(x, y, w, h, [0.0, 0.0, 0.0, if active { 0.6 } else { 0.32 }]);
            if active {
                ui.rect(x, y, w, 2.0 * dp, col([235, 200, 90], 1.0));
            }
            let mut v = icon_3d(&tris, x + w * 0.5, y + h * 0.56, w * 0.86, h * 0.62);
            if !active {
                dim(&mut v, 0.5);
            }
            ui.model(v);
            let tc = if active {
                [240, 240, 230]
            } else {
                [160, 160, 155]
            };
            ui.text(x + 3.0 * dp, y + 3.0 * dp, ts, col(tc, 1.0), num);
            if let Sel::Nade(n) = sel {
                let count = self.nades[n.index()];
                if count > 1 {
                    let t = format!("x{count}");
                    let tw = Ui::text_width(&t, ts);
                    ui.text(
                        x + w - tw - 3.0 * dp,
                        y + h - 8.0 * ts - 3.0 * dp,
                        ts,
                        col(n.hud_color(), 1.0),
                        t,
                    );
                } else {
                    ui.rect(
                        x + w * 0.25,
                        y + h - 4.0 * dp,
                        w * 0.5,
                        2.0 * dp,
                        col(n.hud_color(), 0.9),
                    );
                }
            }
        }
    }

    fn draw_loadout(
        &self,
        ui: &mut Ui,
        size: (f32, f32),
        s: f32,
        bottom: f32,
        col: &dyn Fn([u8; 3], f32) -> [f32; 4],
    ) {
        let (w, h) = (104.0 * s, 25.0 * s);
        let gap = 2.0 * s;
        // (v491 : dans le bord sûr de droite de l'écran.)
        let x = size.0 - minelib_platform::safe_insets()[2] - w - 8.0 * s;
        let rows = self.loadout_rows();
        let mut y = bottom - rows.len() as f32 * (h + gap);
        for (num, items) in rows {
            let active = items.iter().any(|(sel, _)| *sel == self.sel);
            let a = if active { 0.55 } else { 0.3 };
            ui.rect(x, y, w, h, [0.0, 0.0, 0.0, a]);
            if active {
                ui.rect(x, y, 2.0 * s, h, col([235, 200, 90], 1.0));
            }
            let tc = if active {
                [240, 240, 230]
            } else {
                [150, 150, 145]
            };
            ui.text(x + 5.0 * s, y + h * 0.5 - 4.0 * s, s, col(tc, 1.0), num);
            let left = x + 16.0 * s;
            let avail = w - 18.0 * s;
            if let [(_, tris)] = items.as_slice() {
                // Arme : une grande icône.
                let mut v = icon_3d(tris, left + avail * 0.5, y + h * 0.5, avail * 0.9, h * 0.8);
                if !active {
                    dim(&mut v, 0.45);
                }
                ui.model(v);
            } else {
                // Grenades : 4 cases fixes (4 types au plus), une icône par type avec sa
                // couleur repère dessous, ou « x2 » quand on en porte deux.
                let slot = avail / equip::MAX_NADES as f32;
                for (k, (sel, tris)) in items.iter().enumerate() {
                    let Sel::Nade(n) = *sel else { continue };
                    let cx = left + slot * (k as f32 + 0.5);
                    let held = *sel == self.sel;
                    let mut v = icon_3d(tris, cx, y + h * 0.38, slot * 0.8, h * 0.58);
                    if !held {
                        dim(&mut v, if active { 0.7 } else { 0.45 });
                    }
                    ui.model(v);
                    let alpha = if held { 1.0 } else { 0.55 };
                    let count = self.nades[n.index()];
                    if count > 1 {
                        let t = format!("x{count}");
                        let tw = Ui::text_width(&t, s);
                        ui.text(
                            cx - tw * 0.5,
                            y + h - 8.5 * s,
                            s,
                            col(n.hud_color(), alpha),
                            t,
                        );
                    } else {
                        let bw = slot * 0.55;
                        ui.rect(
                            cx - bw * 0.5,
                            y + h - 4.5 * s,
                            bw,
                            2.0 * s,
                            col(n.hud_color(), alpha),
                        );
                    }
                }
            }
            y += h + gap;
        }
    }

    /// (v216) Feu des molotovs qui brûlent, pour le rendu. (v217) Une boîte de flammes par
    /// case en feu (un vrai volume, voir flame.wgsl), avec les côtés où la case voisine
    /// brûle aussi : le feu ne s'amincit qu'au bord de la surface qui brûle. Il prend en un
    /// tiers de seconde et s'éteint pendant sa dernière seconde.
    pub fn flames(&self) -> Vec<minelib_render::Flame> {
        let mut out = Vec::new();
        for e in &self.effects {
            let Effect::Fire(cells, age, _, heat) = e else {
                continue;
            };
            let force =
                (age / 0.35).clamp(0.0, 1.0) * (equip::FIRE_LIFE - age).clamp(0.0, 1.0);
            let key = |c: &Vec3| (c.x.floor() as i32, c.z.floor() as i32);
            // (v372) Les cases étouffées par une fumigène ne brûlent pas : le feu s'amincit
            // au bord de la fumée comme au bord de la surface qui brûle.
            let burning: std::collections::HashSet<(i32, i32)> = equip::lit_cells(cells, heat)
                .map(|c| key(&c))
                .collect();
            for (i, c) in cells.iter().enumerate() {
                if heat[i] <= 0.02 {
                    continue;
                }
                // Tirage fixe par case : elle garde sa hauteur.
                let h = ((c.x * 12.9898 + c.z * 78.233).sin() * 43758.547)
                    .fract()
                    .abs();
                let (x, z) = key(c);
                let sides = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .enumerate()
                    .filter(|(_, (dx, dz))| burning.contains(&(x + dx, z + dz)))
                    .fold(0u32, |m, (k, _)| m | 1 << k);
                out.push(minelib_render::Flame {
                    pos: c.to_array(),
                    height: 2.0 + 0.25 * h,
                    seed: i as f32 * 7.31 + h * 50.0,
                    force: force * heat[i],
                    sides: sides as f32,
                    _pad: 0.0,
                });
            }
        }
        out
    }

    /// (v216) Essais : feu de molotov allumé directement en `p` (variable MINELIB_FEU).
    pub fn spawn_test_fire(&mut self, p: Vec3, world: &World) {
        let (cx, cz) = (p.x.floor() as i32, p.z.floor() as i32);
        let mut cells = Vec::new();
        for dz in -2..=2i32 {
            for dx in -2..=2i32 {
                if dx * dx + dz * dz > 5 {
                    continue;
                }
                let (x, z) = (cx + dx, cz + dz);
                let mut y = p.y.floor() as i32 + 1;
                for _ in 0..64 {
                    if world.get(x, y - 1, z).is_solid() && !world.get(x, y, z).is_solid() {
                        cells.push(Vec3::new(x as f32 + 0.5, y as f32, z as f32 + 0.5));
                        break;
                    }
                    y -= 1;
                }
            }
        }
        // (v249) Le sol noircit dessous, comme sous un vrai molotov ; (v372) pas dans une
        // fumigène, où il ne prend pas.
        let heat: Vec<f32> = cells
            .iter()
            .map(|c| {
                if equip::fire_in_smoke(&self.effects, *c) {
                    0.0
                } else {
                    1.0
                }
            })
            .collect();
        let lit: Vec<Vec3> = equip::lit_cells(&cells, &heat).collect();
        self.traces.burn(&lit);
        self.effects.push(Effect::Fire(cells, 0.0, 0, heat));
    }

    /// (v249) Essais (variable MINELIB_SANG) : devant soi, à `d` blocs le long de `dir`, un
    /// joueur touché par trois balles puis par un coup de couteau (le sang gicle sur ce
    /// qu'il y a derrière), une rafale sur les blocs, une entaille, et la suie d'une grenade
    /// au sol.
    pub fn spawn_test_traces(&mut self, world: &World, eye: Vec3, dir: Vec3, d: f32) {
        let side = dir.cross(Vec3::Y).normalize_or(Vec3::X);
        let at = eye + dir * d;
        for k in [-1.0f32, 0.0, 1.0] {
            let hit = at + side * (0.25 * k) + Vec3::Y * (0.1 * k);
            self.traces.blood(world, hit, eye, false);
        }
        self.traces.blood(world, at - side * 1.6, eye - side * 1.6, true);
        let dirs: Vec<Vec3> = (0..12)
            .map(|k| {
                let (a, b) = ((k % 4) as f32 - 1.5, (k / 4) as f32 - 1.0);
                (dir + side * (0.05 * a + 0.22) + Vec3::Y * (0.05 * b)).normalize()
            })
            .collect();
        self.shot_seen(world, 0, eye, &dirs);
        // (v264) Un éventail de tirs, à deux hauteurs : un impact sur chaque matière d'un
        // rang de blocs d'essai.
        for half in [-1.0f32, 1.0] {
            let fan: Vec<Vec3> = (0..16)
                .map(|k| {
                    let a = half * (0.03 + 0.062 * k as f32);
                    (dir + side * a + Vec3::Y * (0.05 * (k % 3) as f32 - 0.02)).normalize()
                })
                .collect();
            self.shot_seen(world, 0, eye, &fan);
        }
        self.shot_seen(world, crate::netgame::KNIFE_LIGHT, at + side * 1.2, &[dir]);
        if let Some(h) = raycast(world, (at - side * 2.5).into(), [0.0, -1.0, 0.0], 12.0) {
            let ground = at - side * 2.5 - Vec3::Y * (h.distance - 0.1);
            self.traces.scorch(world, ground, 2.4, 1.0);
        }
    }

    /// Essais : fumigène posée directement en `p` (variable MINELIB_SMOKE).
    pub fn spawn_test_smoke(&mut self, p: Vec3, world: &World) {
        let mut rnd = || 0.5;
        // Posée au sol, comme une grenade qui a fini de rouler.
        let mut p = p;
        let solid = |p: Vec3| {
            world
                .get(
                    p.x.floor() as i32,
                    p.y.floor() as i32 - 1,
                    p.z.floor() as i32,
                )
                .is_solid()
        };
        for _ in 0..64 {
            if solid(p) {
                break;
            }
            p.y -= 1.0;
        }
        p.y = p.y.floor() + 0.05;
        let c = equip::SmokeCloud::new(p, world, &mut rnd);
        self.effects.push(Effect::Smoke(c));
    }

    /// Fumigènes en cours, pour le rendu en volume.
    pub fn smoke_volumes(&self) -> Vec<minelib_render::SmokeVolume<'_>> {
        self.effects
            .iter()
            .filter_map(|e| match e {
                Effect::Smoke(c) => Some(minelib_render::SmokeVolume {
                    id: c.id,
                    origin: c.origin,
                    cell: equip::SMOKE_CELL,
                    dims: c.dims,
                    cells: &c.cells,
                    grow: equip::smoke_grow(c.age),
                    age: c.age,
                    tunnels: c
                        .tunnels
                        .iter()
                        .map(|t| (t.a, t.b, equip::tunnel_radius(t.age)))
                        .collect(),
                    bounds: c.bounds,
                }),
                _ => None,
            })
            .collect()
    }

    /// Effets plein écran : flash (blanc qui s'estompe) et fumée quand on est dedans.
    /// `eye` : position de l'œil.
    pub fn screen_fx(&self, ui: &mut Ui, size: (f32, f32), _eye: Vec3) {
        if self.blind > 0.0 {
            // Totalement blanc tant qu'il reste plus d'une seconde, puis s'éclaircit.
            let a = self.blind.min(1.0);
            ui.rect(0.0, 0.0, size.0, size.1, [1.0, 1.0, 1.0, a]);
        }
    }

    /// Viseur façon CS:GO (classique dynamique, vert) : quatre traits autour du centre,
    /// écartés selon l'imprécision du moment (course, saut). Aucun viseur avec les fusils
    /// de précision (AWP, SSG 08, G3SG1, SCAR-20) : on vise à la lunette ou au jugé.
    fn draw_crosshair(&self, ui: &mut Ui, size: (f32, f32), s: f32) {
        if self.overhead || self.sniper_scope() || self.scope_mag().is_some() || self.buy_open {
            return;
        }
        let (cx, cy) = ((size.0 / 2.0).round(), (size.1 / 2.0).round());
        // Écart en pixels : le cône d'imprécision projeté à l'écran.
        let focal = (size.1 / 2.0) / (crate::session::FOV.to_radians() / 2.0).tan();
        let spread_px = (self.cur_spread.to_radians().tan() * focal).min(size.1 * 0.2);
        let gap = (1.5 * s + spread_px).round();
        let len = (3.5 * s).round();
        let t = (s * 0.67).round().max(1.0);
        let green = [0.0, 0.85, 0.05, 1.0];
        let outline = [0.0, 0.0, 0.0, 0.6];
        // Marqueur de touche : petite croix en diagonale (rouge à la tête).
        if self.hit_marker.0 > 0.0 {
            let c = if self.hit_marker.1 {
                [1.0, 0.25, 0.2, 1.0]
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            let a = (self.hit_marker.0 / 0.25).min(1.0);
            let c = [c[0], c[1], c[2], a];
            for k in 0..4 {
                let (dx, dy) = [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)][k];
                for i in 0..4 {
                    let d = (4.0 + i as f32) * s;
                    ui.rect(cx + dx * d - s / 2.0, cy + dy * d - s / 2.0, s, s, c);
                }
            }
        }
        let half = (t / 2.0).floor();
        let bars = [
            (cx - gap - len, cy - half, len, t),
            (cx + gap, cy - half, len, t),
            (cx - half, cy - gap - len, t, len),
            (cx - half, cy + gap, t, len),
        ];
        for (x, y, w, h) in bars {
            ui.rect(x - 1.0, y - 1.0, w + 2.0, h + 2.0, outline);
        }
        for (x, y, w, h) in bars {
            ui.rect(x, y, w, h, green);
        }
    }

    /// Dimensions du menu d'achat : coin, largeur, hauteur, échelle, largeur et hauteur
    /// d'une case.
    fn buy_layout(size: (f32, f32)) -> (f32, f32, f32, f32, f32, f32, f32) {
        let rows = Self::buy_cells_rows();
        // (v517) L'échelle de l'interface en jeu, mais jamais plus que ce qui tient à l'écran
        // (sur téléphone, plus grande, elle le débordait).
        let s = crate::menu::echelle_jeu(size.1)
            .min((size.1 / (42.0 + 20.0 * rows as f32)).floor())
            .min((size.0 / 616.0).floor())
            .max(1.0);
        let cw = 150.0 * s;
        let rh = 20.0 * s;
        let w = cw * 4.0 + 16.0 * s;
        let h = 30.0 * s + rh * rows as f32 + 12.0 * s;
        ((size.0 - w) / 2.0, (size.1 - h) / 2.0, w, h, s, cw, rh)
    }

    /// Colonne et ligne de chaque article : armes par catégorie, et l'équipement (grenades)
    /// sous les armes lourdes, après une ligne de titre.
    /// En ligne, seules les armes de son camp (pas celles de l'adversaire).
    fn buy_grid(&self) -> Vec<(BuyItem, usize, usize)> {
        Self::grid_for(self.online.map(|o| o.team))
    }

    fn grid_for(team: Option<u8>) -> Vec<(BuyItem, usize, usize)> {
        let mut v = Vec::new();
        for (ci, cat) in Category::ALL.into_iter().enumerate() {
            for (k, (i, _)) in WEAPONS
                .iter()
                .enumerate()
                .filter(|(_, d)| d.category == cat)
                .filter(|(_, d)| team.is_none_or(|t| d.side().is_none_or(|s| s == t)))
                .enumerate()
            {
                v.push((BuyItem::Weapon(i), ci, k));
            }
        }
        let heavy = Category::ALL
            .iter()
            .position(|c| *c == Category::Heavy)
            .unwrap_or(2);
        let below = WEAPONS
            .iter()
            .filter(|d| d.category == Category::Heavy)
            .count()
            + 1;
        for (k, n) in Nade::ALL.into_iter().enumerate() {
            v.push((BuyItem::Nade(n), heavy, below + k));
        }
        for (k, (g, _)) in GEAR.into_iter().enumerate() {
            v.push((BuyItem::Gear(g), heavy, below + Nade::ALL.len() + k));
        }
        v
    }

    /// Prix, possédé, achetable (camp, argent, temps et zone d'achat en ligne).
    fn buy_state(&self, item: BuyItem) -> (u32, bool, bool) {
        let (price, owned, mut ok) = match item {
            BuyItem::Weapon(i) => (
                WEAPONS[i].price,
                self.primary.is_some_and(|g| g.def == i)
                    || self.secondary.is_some_and(|g| g.def == i),
                true,
            ),
            BuyItem::Nade(n) => (n.price(), self.nades[n.index()] > 0, self.can_buy_nade(n)),
            BuyItem::Gear(g) => {
                let o = self.online.unwrap_or_default();
                let owned = match g {
                    minelib_net::game::ITEM_KEVLAR => o.armor >= 100,
                    minelib_net::game::ITEM_HELMET => o.armor >= 100 && o.helmet,
                    _ => o.kit,
                };
                let side_ok = g != minelib_net::game::ITEM_KIT || o.team == minelib_net::game::CT;
                (
                    gear_price(g, &o),
                    owned,
                    side_ok && !owned && self.online.is_some(),
                )
            }
        };
        if let Some(o) = self.online {
            if let BuyItem::Weapon(i) = item {
                ok &= WEAPONS[i].side().is_none_or(|s| s == o.team);
            }
            ok &= o.can_buy && (o.warmup || o.money >= price);
        }
        (price, owned, ok)
    }

    fn item_code(item: BuyItem) -> u16 {
        match item {
            BuyItem::Weapon(i) => i as u16,
            BuyItem::Nade(n) => minelib_net::game::ITEM_NADE + n.index() as u16,
            BuyItem::Gear(g) => g,
        }
    }

    fn buy_cells_rows() -> usize {
        Self::grid_for(None)
            .iter()
            .map(|c| c.2 + 1)
            .max()
            .unwrap_or(10)
    }

    /// Article du menu d'achat sous le curseur.
    fn buy_at(&self, size: (f32, f32), x: f32, y: f32) -> Option<BuyItem> {
        let (px, py, _, _, s, cw, rh) = Self::buy_layout(size);
        self.buy_grid().into_iter().find_map(|(it, ci, k)| {
            let (bx, by) = (px + 8.0 * s + ci as f32 * cw, py + 28.0 * s + k as f32 * rh);
            (x >= bx && x < bx + cw - 4.0 * s && y >= by && y < by + rh - 2.0 * s).then_some(it)
        })
    }

    /// Clic dans le menu d'achat.
    pub fn buy_click(&mut self, size: (f32, f32), cursor: (f32, f32)) {
        // En ligne : la demande part à l'hôte, qui vérifie l'argent et donne l'objet.
        if self.online.is_some() {
            if let Some(item) = self.buy_at(size, cursor.0, cursor.1) {
                if self.buy_state(item).2 {
                    self.requests.push(Self::item_code(item));
                    // (v177) Revendable dans cette manche (l'hôte en décide).
                    self.bought.push((Self::item_code(item), None));
                }
                self.hold_fire = true;
            }
            return;
        }
        match self.buy_at(size, cursor.0, cursor.1) {
            // Solo : prix affiché, mais rien n'est débité (le solde reste à 0).
            // (v177) Le menu reste ouvert après un achat.
            Some(BuyItem::Weapon(i)) => {
                let prev = if WEAPONS[i].primary() {
                    self.primary
                } else {
                    self.secondary
                };
                self.bought.push((i as u16, prev));
                self.buy(i);
                self.hold_fire = true;
            }
            // Les grenades s'ajoutent (le menu reste ouvert), dans les limites de CS.
            Some(BuyItem::Nade(n)) => {
                if self.buy_nade(n) {
                    self.bought.push((Self::item_code(BuyItem::Nade(n)), None));
                }
                self.hold_fire = true;
            }
            Some(BuyItem::Gear(_)) | None => {}
        }
    }

    fn draw_buy(
        &self,
        ui: &mut Ui,
        size: (f32, f32),
        cursor: Option<(f32, f32)>,
        s: f32,
        col: &dyn Fn([u8; 3], f32) -> [f32; 4],
    ) {
        // (v517) L'échelle du menu (celle qui tient à l'écran), pas celle du reste de
        // l'interface (sur téléphone, plus grande).
        let (px, py, w, h, s_menu, cw, rh) = Self::buy_layout(size);
        let s = s_menu.min(s);
        ui.rect(0.0, 0.0, size.0, size.1, [0.0, 0.0, 0.0, 0.35]);
        ui.rect(px, py, w, h, [0.02, 0.025, 0.03, 0.92]);
        ui.text(
            px + 8.0 * s,
            py + 6.0 * s,
            s * 1.5,
            col([240, 240, 240], 1.0),
            "Menu d'achat",
        );
        let solde = match self.online {
            Some(o) if o.warmup => "Échauffement : achats gratuits".to_string(),
            Some(o) if !o.can_buy => format!("Solde : {} $   (achats fermés)", o.money),
            Some(o) => format!("Solde : {} $", o.money),
            None => format!("Solde : {} $   (solo : achats gratuits)", self.money),
        };
        let tw = Ui::text_width(&solde, s);
        ui.text(
            px + w - tw - 8.0 * s,
            py + 9.0 * s,
            s,
            col([120, 220, 120], 1.0),
            solde,
        );
        let hover = cursor.and_then(|(x, y)| self.buy_at(size, x, y));
        for (ci, cat) in Category::ALL.into_iter().enumerate() {
            let x = px + 8.0 * s + ci as f32 * cw;
            ui.text(x, py + 19.0 * s, s, col([200, 170, 90], 1.0), cat.label());
        }
        // Titre de l'équipement, sous les armes lourdes.
        if let Some((_, ci, k)) = self
            .buy_grid()
            .into_iter()
            .find(|c| matches!(c.0, BuyItem::Nade(_)))
        {
            let x = px + 8.0 * s + ci as f32 * cw;
            let y = py + 28.0 * s + (k - 1) as f32 * rh;
            let t = format!("Équipement ({} / {})", self.nade_count(), equip::MAX_NADES);
            ui.text(x, y + 7.0 * s, s, col([200, 170, 90], 1.0), t);
        }
        for (item, ci, k) in self.buy_grid() {
            let x = px + 8.0 * s + ci as f32 * cw;
            let y = py + 28.0 * s + k as f32 * rh;
            let (price, owned, enabled) = self.buy_state(item);
            let name = match item {
                BuyItem::Weapon(i) => WEAPONS[i].name.to_string(),
                BuyItem::Nade(n) => {
                    let have = self.nades[n.index()];
                    if have > 0 {
                        format!("{} x{}", n.name(), have)
                    } else {
                        n.name().to_string()
                    }
                }
                BuyItem::Gear(g) => GEAR
                    .iter()
                    .find(|(c, _)| *c == g)
                    .map_or("?", |(_, n)| n)
                    .to_string(),
            };
            let bg = if hover == Some(item) && enabled {
                col([70, 90, 120], 0.95)
            } else if owned {
                col([40, 70, 45], 0.9)
            } else {
                col([30, 34, 40], 0.9)
            };
            let (cwi, rhi) = (cw - 4.0 * s, rh - 2.0 * s);
            ui.rect(x, y, cwi, rhi, bg);
            // Modèle 3D de l'arme, de profil, derrière son nom.
            let tris: Vec<weapons::Tri> = match item {
                BuyItem::Weapon(i) => weapons::model(i).tris.clone(),
                BuyItem::Nade(n) => equip::nade_model(n),
                BuyItem::Gear(_) => Vec::new(),
            };
            ui.model(icon_3d(
                &tris,
                x + cwi * 0.62,
                y + rhi * 0.5,
                cwi * 0.7,
                rhi * 0.92,
            ));
            let tc = if enabled {
                [235, 235, 235]
            } else {
                [120, 120, 120]
            };
            ui.text(
                x + 3.0 * s,
                y + (rhi - 8.0 * s) / 2.0,
                s,
                col(tc, 1.0),
                name,
            );
            // (v518) Le doigt qui reste appuyé pour revendre : une barre qui se remplit en bas de
            // la case.
            let tenu = self.buy_hold(item, cursor, size);
            if tenu > 0.0 {
                let c = if tenu >= 1.0 {
                    col([240, 190, 90], 1.0)
                } else {
                    col([200, 200, 210], 0.9)
                };
                ui.rect(x, y + rhi - 2.0 * s, cwi * tenu, 2.0 * s, c);
            }
            // (v177) Achat de cette manche : revendable (clic droit).
            let p = if self.can_sell(item) {
                format!("{price} $  ↺")
            } else {
                format!("{price} $")
            };
            let pw = Ui::text_width(&p, s);
            ui.text(
                x + cwi - 4.0 * s - pw,
                y + (rhi - 8.0 * s) / 2.0,
                s,
                col([150, 210, 150], 1.0),
                p,
            );
        }
        let info = match hover {
            Some(BuyItem::Weapon(i)) => {
                let d = &WEAPONS[i];
                format!(
                    "{} : {} dégâts, {} coups/min, chargeur {}{}",
                    d.name,
                    d.damage * d.pellets.max(1),
                    d.rpm as u32,
                    d.magazine,
                    if d.auto { ", automatique" } else { "" }
                )
            }
            Some(BuyItem::Nade(n)) => {
                format!("{} : {} au plus, 4 grenades en tout", n.name(), n.max())
            }
            Some(BuyItem::Gear(minelib_net::game::ITEM_KIT)) => {
                "Kit de désamorçage (CT) : désamorce en 5 s au lieu de 10.".to_string()
            }
            Some(BuyItem::Gear(minelib_net::game::ITEM_HELMET)) => {
                "Gilet + casque : protège le corps et la tête.".to_string()
            }
            Some(BuyItem::Gear(_)) => "Gilet : protège le corps (pas la tête).".to_string(),
            None => String::new(),
        };
        // (v177) Revente : clic droit sur un achat de cette manche (remboursé en entier).
        // (v518) Au doigt : rester appuyé dessus.
        let (geste, sur) = if self.buy_finger {
            ("rester appuyé", "rester appuyé sur")
        } else {
            ("clic droit", "clic droit sur")
        };
        let info = match hover {
            Some(item) if self.can_sell(item) => {
                format!("{info}   —   {geste} : revendre (remboursé)")
            }
            _ if !self.bought.is_empty() => {
                format!("{info}   ({sur} un achat de cette manche : le revendre)")
            }
            _ => info,
        };
        ui.text(
            px + 8.0 * s,
            py + h - 10.0 * s,
            s,
            col([200, 200, 210], 1.0),
            info,
        );
    }

    /// Entrées propres au menu d'achat ouvert (clic), à appeler avec le curseur libre.
    /// (v518) `dt` : pour le doigt qui reste appuyé (revendre).
    pub fn buy_input(&mut self, input: &Input, size: (f32, f32), dt: f32) {
        if !self.buy_open {
            self.buy_press = None;
            return;
        }
        // (v495) Règle des boutons du jeu : un achat (clic gauche) ou une revente (clic droit) au
        // relâcher, seulement si le clic a été appuyé et relâché sur le même objet du menu.
        use minelib_platform::Mouse;
        // (v518) Au doigt : le doigt fait le clic gauche ; resté appuyé sans glisser sur un achat
        // de cette manche, il le revend en se levant (au lieu d'acheter).
        let doigt = !input.fingers.is_empty();
        if input.mouse_pressed(Mouse::Left) {
            self.buy_finger = doigt;
            self.buy_press = doigt.then_some((0.0, false));
        }
        let long = match &mut self.buy_press {
            Some((t, glisse)) => {
                if let (Some(c), Some(p)) = (input.cursor, input.mouse_pressed_at(Mouse::Left)) {
                    let bouge = (c.0 - p.0).hypot(c.1 - p.1);
                    *glisse |= bouge > BUY_SLIDE * crate::menu::echelle_jeu(size.1);
                }
                *t += dt;
                *t >= BUY_HOLD_S && !*glisse
            }
            None => false,
        };
        if input.mouse_released(Mouse::Left) || !input.mouse_held(Mouse::Left) {
            self.buy_press = None;
        }
        for (button, sell) in [(Mouse::Left, false), (Mouse::Right, true)] {
            if !input.mouse_released(button) {
                continue;
            }
            let (Some(c), Some(p)) = (input.cursor, input.mouse_pressed_at(button)) else {
                continue;
            };
            let at = |q: (f32, f32)| self.buy_at(size, q.0, q.1);
            if at(c).is_none() || at(c) != at(p) {
                continue;
            }
            if sell || (long && button == Mouse::Left) {
                // (Resté appuyé sur ce qu'on ne peut pas revendre : rien.)
                self.sell_click(size, c);
            } else {
                self.buy_click(size, c);
            }
        }
    }

    /// (v518) Le doigt resté appuyé sur `item` sans glisser : où en est l'appui (0 à 1 : à 1,
    /// il revend en se levant), pour le montrer sur la case.
    fn buy_hold(&self, item: BuyItem, cursor: Option<(f32, f32)>, size: (f32, f32)) -> f32 {
        match (self.buy_press, cursor) {
            (Some((t, false)), Some(c))
                if self.buy_at(size, c.0, c.1) == Some(item) && self.can_sell(item) =>
            {
                (t / BUY_HOLD_S).min(1.0)
            }
            _ => 0.0,
        }
    }

    /// (v490) Peut-on acheter maintenant ? (Hors ligne : toujours ; en ligne : pendant le temps
    /// d'achat, dans son départ, ou à l'échauffement.) Le bouton d'achat des commandes
    /// tactiles n'est montré qu'alors.
    pub fn can_buy_now(&self) -> bool {
        self.online.is_none_or(|o| o.can_buy || o.warmup)
    }

    /// (v177) Achat de cette manche revendable (clic droit dans le menu) ?
    pub fn can_sell(&self, item: BuyItem) -> bool {
        let code = Self::item_code(item);
        self.bought.iter().any(|b| b.0 == code) && self.online.is_none_or(|o| o.can_buy || o.warmup)
    }

    /// (v177) Clic droit dans le menu d'achat : revend un achat de cette manche (remboursé
    /// en entier par l'hôte, qui redit ce qu'on porte ; en solo, l'arme d'avant revient).
    pub fn sell_click(&mut self, size: (f32, f32), cursor: (f32, f32)) {
        let Some(item) = self.buy_at(size, cursor.0, cursor.1) else {
            return;
        };
        if !self.can_sell(item) {
            return;
        }
        let code = Self::item_code(item);
        let Some(i) = self.bought.iter().rposition(|b| b.0 == code) else {
            return;
        };
        let (_, prev) = self.bought.remove(i);
        self.hold_fire = true;
        if self.online.is_some() {
            self.sells.push(code);
            return;
        }
        match item {
            BuyItem::Weapon(w) => {
                if WEAPONS[w].primary() {
                    self.primary = prev;
                    if self.primary.is_none() && self.sel == Sel::Primary {
                        self.select(Sel::Secondary);
                    }
                } else {
                    self.secondary = prev;
                }
                self.reload = None;
                self.scoped = 0;
            }
            BuyItem::Nade(n) => {
                let k = &mut self.nades[n.index()];
                *k = k.saturating_sub(1);
            }
            BuyItem::Gear(_) => {}
        }
    }
}

/// Icône 3D d'un modèle pour l'interface : vu de trois quarts (canon vers la droite),
/// centré en (`cx`, `cy`) et tenant dans `w` × `h` pixels.
/// Assombrit une icône (objet pas en main).
fn dim(v: &mut [VmVertex], k: f32) {
    for vert in v {
        for c in 0..3 {
            vert.color[c] *= k;
        }
    }
}

fn icon_3d(tris: &[weapons::Tri], cx: f32, cy: f32, w: f32, h: f32) -> Vec<VmVertex> {
    let rot =
        Mat4::from_rotation_x(0.35) * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2 + 0.45);
    let pts: Vec<Vec3> = tris
        .iter()
        .flat_map(|t| t.p)
        .map(|p| rot.transform_point3(p))
        .collect();
    if pts.is_empty() {
        return Vec::new();
    }
    let mn = pts.iter().fold(Vec3::splat(f32::MAX), |a, p| a.min(*p));
    let mx = pts.iter().fold(Vec3::splat(f32::MIN), |a, p| a.max(*p));
    let ext = (mx - mn).max(Vec3::splat(1e-4));
    let k = (w / ext.x).min(h / ext.y);
    let c = (mn + mx) * 0.5;
    let sun = Vec3::new(0.3, 0.9, 0.6).normalize();
    let mut out = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        let p = t.p.map(|p| rot.transform_point3(p));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        let shade = 0.5 + 0.5 * n.dot(sun).abs();
        let col = t.color.map(|v| ((v * 2.2 + 0.02) * shade).min(1.0) * 0.8);
        for q in p {
            out.push(VmVertex {
                clip: [
                    cx + (q.x - c.x) * k,
                    cy - (q.y - c.y) * k,
                    // Profondeur (Z inversé) : le plus proche gagne.
                    0.5 + (q.z - c.z) / ext.z.max(1e-3) * 0.01,
                    1.0,
                ],
                uv: [0.0, 0.0],
                layer: NO_TEXTURE,
                _pad: 0,
                color: [col[0], col[1], col[2], 1.0],
            });
        }
    }
    out
}

/// Triangles d'un modèle placés par `m`, ombrés comme les armes.
fn draw_tris(out: &mut Vec<VmVertex>, proj: Mat4, m: Mat4, tris: &[weapons::Tri], light: [f32; 3]) {
    let mvp = proj * m;
    let sun = Vec3::new(0.3, 0.9, 0.4).normalize();
    for t in tris {
        let n = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).normalize_or_zero();
        let n = m.transform_vector3(n);
        let shade = 0.45 + 0.55 * n.dot(sun).abs();
        let c = t.color.map(|v| (v * 2.2 + 0.015) * shade);
        for p in t.p {
            out.push(VmVertex {
                clip: (mvp * p.extend(1.0)).to_array(),
                uv: [0.0, 0.0],
                layer: NO_TEXTURE,
                _pad: 0,
                color: [c[0] * light[0], c[1] * light[1], c[2] * light[2], 1.0],
            });
        }
    }
}

/// Direction du regard (lacet, tangage).
fn look_dir(yaw: f32, pitch: f32) -> Vec3 {
    Vec3::new(
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        -yaw.cos() * pitch.cos(),
    )
}

fn push_tri(out: &mut Vec<VmVertex>, vp: Mat4, p: [Vec3; 3], color: [f32; 4]) {
    push_tri_c(out, vp, p, [color; 3]);
}

/// Triangle avec une couleur par sommet (dégradé).
fn push_tri_c(out: &mut Vec<VmVertex>, vp: Mat4, p: [Vec3; 3], colors: [[f32; 4]; 3]) {
    let clip = p.map(|q| vp * q.extend(1.0));
    // Derrière la caméra : on saute le triangle entier.
    if clip.iter().any(|c| c.w <= 0.01) {
        return;
    }
    for (c, color) in clip.iter().zip(colors) {
        out.push(VmVertex {
            clip: c.to_array(),
            uv: [0.0, 0.0],
            layer: NO_TEXTURE,
            _pad: 0,
            color,
        });
    }
}

fn quad(out: &mut Vec<VmVertex>, vp: Mat4, c: Vec3, u: Vec3, v: Vec3, color: [f32; 4]) {
    let (a, b, cc, d) = (c - u - v, c + u - v, c + u + v, c - u + v);
    push_tri(out, vp, [a, b, cc], color);
    push_tri(out, vp, [cc, d, a], color);
}

/// Premier bloc qui cache la vue le long du rayon : ni les blocs invisibles (barrières),
/// ni le verre et l'eau (on voit les impacts à travers). (v251) Ni les barreaux : toute leur
/// forme compte maintenant (plus seulement leur poteau du milieu), et on voit au travers.
pub(crate) fn raycast_view(
    world: &World,
    origin: [f32; 3],
    dir: [f32; 3],
    max: f32,
) -> Option<minelib_world::raycast::Hit> {
    use minelib_world::registry::{PostKind, Shape};
    minelib_world::raycast::raycast_with(world, origin, dir, max, |id| {
        let d = id.def();
        d.target
            && !d.translucent
            && !matches!(d.shape, Shape::Invisible | Shape::Post(PostKind::Pane))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use minelib_world::{BlockId, ChunkPos};

    /// (v518) Au doigt, dans le menu d'achat : toucher un objet l'achète ; rester appuyé sans
    /// glisser sur un achat de cette manche le revend en se levant (la barre de sa case se
    /// remplit) ; un doigt qui glisse ne revend pas. À la souris, rien ne change : un clic
    /// gauche lent achète, le clic droit revend.
    #[test]
    fn au_doigt_rester_appuye_revend() {
        use minelib_platform::{Finger, FingerPhase, Mouse};
        let size = (1280.0, 720.0);
        let mut f = Fps::new();
        f.buy_open = true;
        let p = (0..size.0 as i32)
            .step_by(4)
            .flat_map(|x| {
                (0..size.1 as i32)
                    .step_by(4)
                    .map(move |y| (x as f32, y as f32))
            })
            .find(|p| f.buy_at(size, p.0, p.1) == Some(BuyItem::Nade(Nade::Flash)))
            .expect("la flash est au menu");
        let flash = |f: &Fps| f.nades[Nade::Flash.index()];
        // Un geste : appui (au doigt ou à la souris), tenu `tenu` secondes, glissé de `glisse`,
        // relâché.
        let geste = |f: &mut Fps, doigt: bool, tenu: f32, glisse: f32| {
            let mut i = Input::default();
            i.cursor = Some(p);
            if doigt {
                i.fingers.push(Finger {
                    id: 1,
                    phase: FingerPhase::Down,
                    pos: p,
                });
            }
            i.press_mouse(Mouse::Left);
            f.buy_input(&i, size, 0.0);
            let mut t = 0.0;
            while t < tenu {
                i.next_frame();
                i.cursor = Some((p.0 + glisse, p.1));
                f.buy_input(&i, size, 0.1);
                t += 0.1;
            }
            i.next_frame();
            i.cursor = Some(p);
            i.release_mouse(Mouse::Left);
            f.buy_input(&i, size, 0.05);
        };
        geste(&mut f, true, 0.1, 0.0);
        assert_eq!(flash(&f), 1, "une tape achète");
        // Tenu : la barre de la case se remplit, puis il revend en se levant.
        let mut i = Input::default();
        i.cursor = Some(p);
        i.fingers.push(Finger {
            id: 1,
            phase: FingerPhase::Down,
            pos: p,
        });
        i.press_mouse(Mouse::Left);
        f.buy_input(&i, size, 0.0);
        i.next_frame();
        f.buy_input(&i, size, 0.25);
        let moitie = f.buy_hold(BuyItem::Nade(Nade::Flash), Some(p), size);
        assert!(moitie > 0.4 && moitie < 0.6, "{moitie}");
        i.next_frame();
        f.buy_input(&i, size, 0.3);
        i.next_frame();
        i.release_mouse(Mouse::Left);
        f.buy_input(&i, size, 0.0);
        assert_eq!(flash(&f), 0, "resté appuyé : revendue");
        assert!(!f.can_sell(BuyItem::Nade(Nade::Flash)));
        // Rester appuyé sur ce qu'on n'a pas acheté : rien (ni achat, ni revente).
        geste(&mut f, true, 0.8, 0.0);
        assert_eq!(flash(&f), 0);
        // La souris : un clic gauche lent achète.
        geste(&mut f, false, 1.0, 0.0);
        assert_eq!(flash(&f), 1);
        // Un doigt qui glisse (sur la même case) : un achat, pas une revente.
        geste(&mut f, true, 0.8, 20.0);
        assert_eq!(flash(&f), 2);
    }

    /// (v491) Au doigt, l'équipement est une barre dont on touche les cases : une par chose
    /// portée, dans l'ordre des modèles dessinés, côte à côte sans se recouvrir, dans l'écran ;
    /// chacune a l'action de ce qu'elle porte (une grenade précise, pas « les grenades »).
    #[test]
    fn la_barre_des_armes_au_doigt_suit_l_equipement() {
        use crate::keys::Action;
        let mut f = Fps::new();
        let size = (2400.0, 1080.0);
        f.nades[Nade::Flash.index()] = 2;
        f.nades[Nade::Smoke.index()] = 1;
        let z = f.loadout_zones(size);
        let portes = f.loadout();
        assert_eq!(z.len(), portes.len());
        // Le même ordre que les modèles de `loadout_rows` (ce qui est dessiné dans la case).
        let dessines: Vec<Sel> = f
            .loadout_rows()
            .into_iter()
            .flat_map(|(_, items)| items.into_iter().map(|i| i.0))
            .collect();
        assert_eq!(dessines, portes);
        let actions: Vec<Action> = z.iter().map(|c| c.1).collect();
        assert!(actions.contains(&Action::FpsKnife));
        assert!(actions.contains(&Action::FpsFlash) && actions.contains(&Action::FpsSmoke));
        assert!(!actions.contains(&Action::FpsHe) && !actions.contains(&Action::FpsBomb));
        let flash = actions.iter().position(|a| *a == Action::FpsFlash).unwrap();
        let smoke = actions.iter().position(|a| *a == Action::FpsSmoke).unwrap();
        assert!(flash < smoke, "dans l'ordre des grenades");
        for (i, (r, _)) in z.iter().enumerate() {
            assert!(r[0] >= 0.0 && r[0] + r[2] <= size.0 && r[1] + r[3] <= size.1);
            assert!(
                r[2] > 0.0 && (r[2] - r[3]).abs() < 1e-3,
                "des cases carrées"
            );
            if let Some((suivant, _)) = z.get(i + 1) {
                assert!(r[0] + r[2] <= suivant[0], "deux cases se recouvrent");
            }
        }
    }

    #[test]
    fn fall_damage_curve() {
        assert_eq!(Fps::fall_damage(4.0, 4.0), 0);
        assert!(Fps::fall_damage(6.0, 4.0) > 0);
        assert!(Fps::fall_damage(8.0, 4.0) < 25);
        assert!((24..=30).contains(&Fps::fall_damage(13.0, 4.0)));
        assert!(Fps::fall_damage(50.0, 4.0) < 100);
    }

    #[test]
    fn buying_click_held_does_not_fire() {
        let w = World::new(0);
        let mut f = Fps::new();
        let size = (1280.0, 720.0);
        let ak = WEAPONS.iter().position(|d| d.name == "AK-47").unwrap();
        // Trouve la case de l'AK-47 dans le menu et clique dessus.
        let mut spot = None;
        'search: for y in (0..720).step_by(4) {
            for x in (0..1280).step_by(4) {
                if f.buy_at(size, x as f32, y as f32) == Some(BuyItem::Weapon(ak)) {
                    spot = Some((x as f32, y as f32));
                    break 'search;
                }
            }
        }
        f.buy_open = true;
        f.buy_click(size, spot.unwrap());
        let held = Controls {
            trigger_held: true,
            trigger_down: true,
            on_ground: true,
            ..Default::default()
        };
        let eye = Vec3::new(0.5, 100.0, 0.5);
        for _ in 0..30 {
            f.update(1.0 / 60.0, &held, &w, eye, 0.0, 0.0);
        }
        assert_eq!(
            f.active().unwrap().mag,
            WEAPONS[ak].magazine,
            "tir avec le clic d'achat"
        );
        // Menu fermé mais souris pas encore reprise : le bouton toujours tenu (vu seulement
        // par `trigger_down`) ne libère pas le tir.
        let menu = Controls {
            trigger_down: true,
            on_ground: true,
            ..Default::default()
        };
        f.block_fire();
        f.update(1.0 / 60.0, &menu, &w, eye, 0.0, 0.0);
        for _ in 0..10 {
            f.update(1.0 / 60.0, &held, &w, eye, 0.0, 0.0);
        }
        assert_eq!(
            f.active().unwrap().mag,
            WEAPONS[ak].magazine,
            "tir après le menu"
        );
        // Relâché puis rappuyé : ça tire.
        f.update(1.0 / 60.0, &Controls::default(), &w, eye, 0.0, 0.0);
        let press = Controls {
            trigger_held: true,
            trigger_down: true,
            trigger_pressed: true,
            on_ground: true,
            ..Default::default()
        };
        f.deploy = 0.0; // arme sortie depuis longtemps
        f.update(1.0 / 60.0, &press, &w, eye, 0.0, 0.0);
        assert!(f.active().unwrap().mag < WEAPONS[ak].magazine);
    }

    #[test]
    fn switching_weapons_waits_before_firing() {
        let w = World::new(0);
        let eye = Vec3::new(0.5, 100.0, 0.5);
        let mut f = Fps::new();
        let ak = WEAPONS.iter().position(|d| d.name == "AK-47").unwrap();
        f.buy(ak);
        let fire = Controls {
            trigger_pressed: true,
            trigger_held: true,
            on_ground: true,
            ..Default::default()
        };
        // 0,7 s après la sortie : toujours rien.
        for _ in 0..42 {
            f.update(1.0 / 60.0, &fire, &w, eye, 0.0, 0.0);
        }
        assert_eq!(
            f.active().unwrap().mag,
            WEAPONS[ak].magazine,
            "tir trop tôt"
        );
        // Après 0,75 s : ça tire.
        for _ in 0..6 {
            f.update(1.0 / 60.0, &fire, &w, eye, 0.0, 0.0);
        }
        assert!(
            f.active().unwrap().mag < WEAPONS[ak].magazine,
            "toujours bloqué"
        );
    }

    #[test]
    fn knife_grenades_and_wheel_like_cs() {
        let mut w = World::new(0);
        w.insert_empty(minelib_world::ChunkPos { x: 0, z: 0 });
        for z in 0..16 {
            for x in 0..16 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        let eye = Vec3::new(8.5, 12.62, 8.5);
        let mut f = Fps::new();
        // Chaque image de ce test arrive bien après la sortie de l'arme (délai ignoré).
        let tick = |f: &mut Fps, c: Controls| {
            f.deploy = 0.0;
            f.update(1.0 / 60.0, &c, &w, eye, 0.0, 0.0)
        };
        // Limites de CS : 2 flashs, une de chaque autre, 4 au total.
        assert!(f.buy_nade(Nade::Flash) && f.buy_nade(Nade::Flash));
        assert!(!f.buy_nade(Nade::Flash));
        assert!(f.buy_nade(Nade::He) && f.buy_nade(Nade::Smoke));
        assert!(!f.buy_nade(Nade::Molotov), "4 grenades au plus");
        f.buy(WEAPONS.iter().position(|d| d.name == "AK-47").unwrap());
        // Molette : principale → pistolet → couteau → HE → flash → fumigène → principale.
        let wheel = |f: &mut Fps| {
            tick(
                f,
                Controls {
                    wheel: 1,
                    ..Default::default()
                },
            )
        };
        let mut seen = vec![f.sel];
        for _ in 0..6 {
            wheel(&mut f);
            seen.push(f.sel);
        }
        assert_eq!(
            seen,
            vec![
                Sel::Primary,
                Sel::Secondary,
                Sel::Knife,
                Sel::Nade(Nade::He),
                Sel::Nade(Nade::Flash),
                Sel::Nade(Nade::Smoke),
                Sel::Primary
            ]
        );
        // Lancer la HE : elle part, explose, et le joueur tout près est blessé.
        tick(
            &mut f,
            Controls {
                nade_key: Some(Nade::He),
                ..Default::default()
            },
        );
        tick(
            &mut f,
            Controls {
                trigger_pressed: true,
                trigger_held: true,
                ..Default::default()
            },
        );
        // (v360) Elle part quand on lâche le bouton.
        assert_eq!(f.nades[Nade::He.index()], 1, "partie sans qu'on lâche le bouton");
        tick(&mut f, Controls::default());
        assert_eq!(f.nades[Nade::He.index()], 0);
        assert_ne!(f.sel, Sel::Nade(Nade::He), "plus de HE en main");
        // Couteau : marque le bloc visé.
        tick(
            &mut f,
            Controls {
                slot: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(f.sel, Sel::Knife);
        let marks = f.traces.count(minelib_render::KIND_SLASH);
        f.deploy = 0.0;
        f.update(
            1.0 / 60.0,
            &Controls {
                trigger_held: true,
                trigger_pressed: true,
                ..Default::default()
            },
            &w,
            eye,
            0.0,
            -1.4,
        );
        // (v445) L'entaille apparaît à la fin du geste (`SLASH_AFTER`).
        for _ in 0..8 {
            f.update(1.0 / 60.0, &Controls::default(), &w, eye, 0.0, -1.4);
        }
        assert_eq!(
            f.traces.count(minelib_render::KIND_SLASH),
            marks + 1,
            "coup de couteau sur le sol"
        );
        assert_eq!(f.traces.count(minelib_render::KIND_HOLE), 0);
    }

    /// (v445) « Je fais une ligne horizontale avec ma souris et du coup la trace du couteau
    /// elle aussi est horizontale » (Viendax) : l'entaille suit le mouvement de la vue
    /// pendant le coup, sur un mur comme sur le sol.
    #[test]
    fn the_knife_slash_follows_the_mouse() {
        let mut w = World::new(0);
        w.insert_empty(minelib_world::ChunkPos { x: 0, z: 0 });
        for x in 0..16 {
            for z in 0..16 {
                w.set(x, 10, z, BlockId::STONE);
            }
            for y in 11..16 {
                w.set(x, y, 6, BlockId::STONE);
            }
        }
        let eye = Vec3::new(8.5, 12.62, 8.5);
        // Un coup au milieu d'un mouvement de la vue de `d` (lacet, tangage) autour de
        // `(0, pitch)`, en 0,4 s : le sens de l'entaille posée.
        let swipe = |d: (f32, f32), pitch: f32| -> Vec3 {
            let mut f = Fps::new();
            f.sel = Sel::Knife;
            for i in -24..=24 {
                let k = i as f32 / 24.0;
                let c = Controls {
                    trigger_held: i == 0,
                    trigger_pressed: i == 0,
                    ..Default::default()
                };
                f.deploy = 0.0;
                f.update(1.0 / 120.0, &c, &w, eye, d.0 * k, pitch + d.1 * k);
            }
            let (decals, _, _) = f.traces.list();
            let slash = decals
                .iter()
                .rev()
                .find(|d| d.kind == minelib_render::KIND_SLASH)
                .expect("entaille posée");
            Vec3::from(slash.tangent)
        };
        // Sur le mur (face +z, devant soi).
        let h = swipe((0.2, 0.0), 0.0);
        assert!(h.x.abs() > 0.97 && h.z.abs() < 1e-3, "horizontale : {h}");
        let v = swipe((0.0, 0.2), 0.0);
        assert!(v.y.abs() > 0.97, "verticale : {v}");
        let diag = swipe((0.15, 0.15), 0.0);
        assert!((diag.x.abs() - diag.y.abs()).abs() < 0.25, "en biais : {diag}");
        // Sur le sol, en regardant ses pieds : un geste de côté reste de côté.
        let floor = swipe((0.2, 0.0), -1.2);
        assert!(floor.x.abs() > 0.9 && floor.y.abs() < 1e-3, "au sol : {floor}");
        // Souris immobile : une entaille quand même (sens au hasard).
        let still = swipe((0.0, 0.0), 0.0);
        assert!(still.is_finite() && (still.length() - 1.0).abs() < 1e-3);
        assert_eq!(
            slash_along(
                eye,
                Vec3::new(8.5, 12.62, 7.0),
                Vec3::Z,
                look_dir(0.0, 0.0),
                look_dir(0.005, 0.0)
            ),
            None,
            "un tremblement de la souris ne compte pas"
        );
    }

    #[test]
    fn r8_fires_only_after_priming() {
        let w = World::new(0);
        let eye = Vec3::new(0.5, 100.0, 0.5);
        let mut f = Fps::new();
        let r8 = WEAPONS
            .iter()
            .position(|d| d.name == "R8 Revolver")
            .unwrap();
        f.buy(r8);
        let hold = Controls {
            trigger_held: true,
            trigger_down: true,
            trigger_pressed: true,
            ..Default::default()
        };
        let mut fired_at = None;
        for i in 0..60 {
            f.update(1.0 / 60.0, &hold, &w, eye, 0.0, 0.0);
            if fired_at.is_none() && f.active().unwrap().mag < WEAPONS[r8].magazine {
                fired_at = Some(i);
            }
        }
        let t = fired_at.expect("le R8 doit tirer") as f32 / 60.0;
        assert!((0.35..0.5).contains(&t), "coup parti après {t} s");
    }

    #[test]
    fn running_widens_the_cone_with_speed() {
        let ak = &WEAPONS[WEAPONS.iter().position(|d| d.name == "AK-47").unwrap()];
        let run = crate::player::FPS_SPRINT;
        let still = spread_deg(ak, 0.0, true, false, false);
        assert_eq!(
            spread_deg(ak, run * 0.3, true, false, false),
            still,
            "lent : précis"
        );
        let walk = spread_deg(ak, crate::player::FPS_WALK, true, false, false);
        let running = spread_deg(ak, run, true, false, false);
        let hopping = spread_deg(ak, run * 1.5, true, false, false);
        assert!(still < walk && walk < running && running < hopping);
        assert!(running > 5.0, "{still} → {running}");
        assert!(spread_deg(ak, run, false, false, false) > running * 2.0);
        // À l'arrêt : droit, sauf arme à lunette sans lunette.
        assert_eq!(still, 0.0);
        let awp = &WEAPONS[WEAPONS.iter().position(|d| d.name == "AWP").unwrap()];
        assert!(spread_deg(awp, 0.0, true, false, false) > 1.0);
        let settled = spread_deg(awp, 0.0, true, false, true);
        assert!((settled - spread_deg(awp, 0.0, true, false, false) * 0.4).abs() < 1e-5);
        assert_eq!(spread_deg(awp, 0.0, true, true, false), 0.0);
        let nova = WEAPONS.iter().find(|d| d.pellets > 1).unwrap();
        assert!(
            spread_deg(nova, 0.0, true, false, false) > 0.0,
            "plombs dispersés"
        );
    }

    #[test]
    fn scopes_cycle_like_cs_and_weapons_switch() {
        let w = World::new(0);
        let eye = Vec3::new(0.5, 100.0, 0.5);
        let mut f = Fps::new();
        let press = |f: &mut Fps, c: Controls| {
            f.deploy = 0.0;
            f.update(1.0 / 60.0, &c, &w, eye, 0.0, 0.0)
        };
        let scope = || Controls {
            scope: true,
            on_ground: true,
            ..Default::default()
        };
        for (name, mags) in [
            ("AWP", &[2.0, 4.0][..]),
            ("SSG 08", &[2.0, 4.0][..]),
            ("AUG", &[2.0][..]),
            ("SG 553", &[2.0][..]),
        ] {
            f.buy(WEAPONS.iter().position(|d| d.name == name).unwrap());
            assert_eq!(f.scope_mag(), None);
            for &m in mags {
                press(&mut f, scope());
                assert_eq!(f.scope_mag(), Some(m), "{name}");
            }
            // Nouveau clic : sans lunette.
            press(&mut f, scope());
            assert_eq!(f.scope_mag(), None, "{name}");
        }
        // ×2 : champ de vision 2 fois plus étroit (en tangente).
        press(&mut f, scope());
        let fov = f.scope_fov().unwrap();
        let ratio = (crate::session::FOV.to_radians() / 2.0).tan() / (fov.to_radians() / 2.0).tan();
        assert!((ratio - 2.0).abs() < 1e-3);
        // Arme précédente, lâcher, racheter.
        let q = || Controls {
            last_weapon: true,
            ..Default::default()
        };
        assert!(f.use_primary);
        press(&mut f, q());
        assert!(!f.use_primary);
        press(&mut f, q());
        assert!(f.use_primary);
        press(
            &mut f,
            Controls {
                drop: true,
                ..Default::default()
            },
        );
        assert!(f.primary.is_none() && !f.use_primary);
        press(
            &mut f,
            Controls {
                rebuy: true,
                ..Default::default()
            },
        );
        assert_eq!(f.active().map(|g| WEAPONS[g.def].name), Some("SG 553"));
    }

    /// Fusil à pompe : une cartouche à la fois ; tirer interrompt le rechargement. Et la
    /// balle traverse un mur d'un bloc : impacts à l'entrée, à la sortie et à l'arrivée.
    #[test]
    fn shotguns_load_shell_by_shell_and_bullets_cross_two_blocks() {
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        for y in 0..16 {
            for x in 0..16 {
                w.set(x, y, 8, BlockId::STONE); // mur d'un bloc
                w.set(x, y, 2, BlockId::STONE); // mur du fond, deux blocs
                w.set(x, y, 1, BlockId::STONE);
            }
        }
        let eye = Vec3::new(8.5, 8.0, 12.5);
        let north = Vec3::new(0.0, 0.0, -1.0);
        // Une torche sur le chemin : la balle passe à travers (pas un bloc).
        w.place_torch(8, 8, 11, None);
        let low = Vec3::new(8.5, 8.3, 12.5);
        let aim = minelib_world::raycast::raycast(&w, low.into(), north.into(), 250.0);
        assert!(
            aim.is_some_and(|h| h.distance < 2.0),
            "la visée touche la torche"
        );
        let p = weapons::bullet_path(&w, low, north, 250.0);
        assert!((p.first - 3.5).abs() < 1e-3, "{}", p.first);
        let p = weapons::bullet_path(&w, eye, north, 250.0);
        assert!((p.first - 3.5).abs() < 1e-3, "{}", p.first);
        // Un bloc invisible (barrière) sur le chemin : ni arrêt, ni demi-dégâts.
        let barrier = minelib_world::registry::registry()
            .by_key("barrier")
            .unwrap();
        w.set(8, 8, 10, barrier);
        let p = weapons::bullet_path(&w, eye, north, 250.0);
        assert!((p.first - 3.5).abs() < 1e-3, "{}", p.first);
        assert_eq!(p.factor_at(3.0), Some(1.0));
        w.set(8, 8, 10, BlockId::AIR);
        // Un bloc (moitié des dégâts), puis le mur du fond de deux blocs : trop épais pour
        // ce qui reste (deux blocs en tout), la balle s'y arrête.
        assert_eq!(p.through.len(), 1, "{:?}", p.through);
        let (exit, last, factor) = p.through[0];
        assert!(
            (exit - 4.5).abs() < 0.05 && (last - 9.5).abs() < 0.05,
            "{exit} {last}"
        );
        assert_eq!(factor, 0.5);
        assert_eq!(p.impacts.len(), 3, "entrée, sortie, arrivée");
        assert_eq!(p.impacts[0].1, Vec3::Z);
        assert_eq!(p.impacts[1].1, -Vec3::Z);
        assert_eq!(p.factor_at(2.0), Some(1.0));
        assert_eq!(p.factor_at(4.0), None, "dans le mur");
        assert_eq!(p.factor_at(7.0), Some(0.5));
        // Depuis l'autre côté du premier mur : le fond fait deux blocs, la balle le
        // traverse avec un quart des dégâts.
        let p = weapons::bullet_path(&w, Vec3::new(8.5, 8.0, 6.5), north, 250.0);
        assert_eq!(p.through.len(), 1, "{:?}", p.through);
        assert_eq!(p.through[0].2, 0.25);
        assert!((p.through[0].0 - 5.5).abs() < 0.05, "{:?}", p.through);
        assert_eq!(p.factor_at(6.0), Some(0.25));

        let mut f = Fps::new();
        let nova = WEAPONS.iter().position(|d| d.name == "Nova").unwrap();
        f.buy(nova);
        let full = WEAPONS[nova].magazine;
        f.active_mut().unwrap().mag = full - 3;
        let step = |f: &mut Fps, c: &Controls, n: usize| {
            for _ in 0..n {
                f.update(1.0 / 60.0, c, &w, eye, 0.0, 0.0);
            }
        };
        let idle = Controls {
            on_ground: true,
            ..Default::default()
        };
        let reload = Controls {
            reload: true,
            ..idle
        };
        step(&mut f, &idle, 90); // arme sortie
        step(&mut f, &reload, 1);
        step(&mut f, &idle, 35); // 0,6 s : une cartouche, pas trois
        assert_eq!(f.active().unwrap().mag, full - 2);
        // Tirer interrompt.
        let fire = Controls {
            trigger_pressed: true,
            trigger_held: true,
            ..idle
        };
        step(&mut f, &fire, 1);
        assert!(f.reload.is_none());
        assert_eq!(f.active().unwrap().mag, full - 3, "un tir");
        // Laissé tranquille : rechargé jusqu'au bout, une par une.
        step(&mut f, &idle, 60);
        step(&mut f, &reload, 1);
        step(&mut f, &idle, 60);
        assert!(f.active().unwrap().mag < full, "pas tout d'un coup");
        step(&mut f, &idle, 120);
        assert_eq!(f.active().unwrap().mag, full);
        assert!(f.reload.is_none());
    }

    #[test]
    fn shooting_uses_ammo_makes_holes_and_recoils() {
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        for y in 0..16 {
            for x in 0..16 {
                w.set(x, y, 4, BlockId::STONE); // mur au nord (z = 4)
            }
        }
        let mut f = Fps::new();
        let ak = WEAPONS.iter().position(|d| d.name == "AK-47").unwrap();
        f.buy(ak);
        assert_eq!(f.money, 0, "solo : achat gratuit, solde inchangé");
        let eye = Vec3::new(8.5, 8.0, 12.5);
        let c = Controls {
            trigger_pressed: true,
            trigger_held: true,
            on_ground: true,
            ..Default::default()
        };
        for _ in 0..120 {
            f.update(1.0 / 60.0, &c, &w, eye, 0.0, 0.0);
            f.tick_effects(1.0 / 60.0, &w);
        }
        let g = f.active().unwrap();
        assert!(g.mag < 30, "des balles tirées");
        let shot = 30 - g.mag as usize;
        // (v249) Un impact par balle, tous gardés (64 au plus avant), jusqu'à la fin de la
        // manche ; le tir d'un autre joueur laisse les siens.
        let holes = f.traces.count(minelib_render::KIND_HOLE);
        assert!(holes >= shot, "{holes} impacts pour {shot} balles");
        let (list, rev, _) = f.decals();
        assert!(list.len() == holes && rev > 0);
        f.shot_seen(&w, ak as u8, eye, &[Vec3::new(0.0, 0.0, -1.0)]);
        assert!(f.traces.count(minelib_render::KIND_HOLE) > holes);
        f.new_round(false, 0, false);
        assert!(f.traces.count(minelib_render::KIND_HOLE) > holes, "échauffement : gardés");
        f.new_round(false, 0, true);
        assert!(f.decals().0.is_empty(), "nouvelle manche : plus de traces");
        assert!(f.punch.0 > 0.5, "la vue remonte");
        // Relâché : le motif et la vue reviennent.
        let idle = Controls {
            on_ground: true,
            ..Default::default()
        };
        for _ in 0..120 {
            f.update(1.0 / 60.0, &idle, &w, eye, 0.0, 0.0);
        }
        assert_eq!(f.spray_n, 0);
        assert!(f.punch.0 < 0.05);
        // Rechargement.
        let r = Controls {
            reload: true,
            on_ground: true,
            ..Default::default()
        };
        f.update(1.0 / 60.0, &r, &w, eye, 0.0, 0.0);
        for _ in 0..200 {
            f.update(1.0 / 60.0, &idle, &w, eye, 0.0, 0.0);
        }
        assert_eq!(f.active().unwrap().mag, 30);
    }

    /// (v372) Un grand sol de pierre (dessus à y = 11), sur quatre chunks.
    fn stone_floor() -> World {
        let mut w = World::new(0);
        for cz in -1..=0 {
            for cx in -1..=0 {
                w.insert_empty(minelib_world::ChunkPos { x: cx, z: cz });
            }
        }
        for z in -16..16 {
            for x in -16..16 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        w
    }

    /// (v372) RÈGLE DE VIENDAX : « le molotov ne doit pas brûler ni faire de dégâts dans la
    /// fumigène ». Lancé dans une fumigène gonflée, rien n'y prend : ni case en feu pour
    /// l'hôte (dégâts des autres), ni flamme dessinée, ni sol brûlé, ni dégât pour qui s'y
    /// tient. Hors de la fumée, il brûle ; à cheval, seules les cases dehors.
    #[test]
    fn a_molotov_does_not_burn_inside_a_smoke() {
        let w = stone_floor();
        let step = 1.0 / 60.0;
        let mut f = Fps::new();
        f.spawn_test_smoke(Vec3::new(0.5, 11.5, 0.5), &w);
        let aside = Vec3::new(0.5, 40.0, 0.5);
        for _ in 0..180 {
            f.tick_world(step, &w, aside);
        }
        // Un molotov tombe au milieu de la fumée.
        let feet = Vec3::new(0.5, 11.0, 0.5);
        f.thrown.push(Thrown::new(Nade::Molotov, feet + Vec3::Y * 0.3, Vec3::ZERO, 7));
        let eye = feet + Vec3::Y * crate::player::EYE;
        for _ in 0..120 {
            f.update(step, &Controls::default(), &w, eye, 0.0, 0.0);
        }
        let fire = f
            .effects
            .iter()
            .find_map(|e| match e {
                Effect::Fire(cells, _, _, heat) => Some((cells.len(), heat.clone())),
                _ => None,
            })
            .expect("le molotov s'est cassé");
        assert!(fire.0 >= 15, "{} cases", fire.0);
        assert!(fire.1.iter().all(|h| *h == 0.0), "étouffé partout : {:?}", fire.1);
        assert!(f.fire_cells().is_empty(), "aucune case qui blesse");
        assert!(f.flames().is_empty(), "aucune flamme dessinée");
        assert_eq!(f.traces.count(minelib_render::KIND_BURN), 0, "sol pas brûlé");
        assert_eq!(f.hp, MAX_HP, "debout au milieu sans rien sentir");
        // Le même hors de la fumée (20 blocs plus loin) : il brûle et blesse.
        let feet = Vec3::new(-12.5, 11.0, -12.5);
        f.thrown.push(Thrown::new(Nade::Molotov, feet + Vec3::Y * 0.3, Vec3::ZERO, 7));
        let eye = feet + Vec3::Y * crate::player::EYE;
        for _ in 0..60 {
            f.update(step, &Controls::default(), &w, eye, 0.0, 0.0);
        }
        assert!(f.fire_cells().len() >= 15);
        assert!(f.flames().len() >= 15);
        assert!(f.traces.count(minelib_render::KIND_BURN) > 0);
        assert!(f.hp < MAX_HP - 20, "vie {}", f.hp);
        // Au bord de la fumée (son rayon : 4,65 blocs) : les cases dedans sont éteintes,
        // celles dehors brûlent.
        let mut g = Fps::new();
        g.spawn_test_smoke(Vec3::new(0.5, 11.5, 0.5), &w);
        for _ in 0..180 {
            g.tick_world(step, &w, aside);
        }
        g.thrown.push(Thrown::new(
            Nade::Molotov,
            Vec3::new(5.5, 11.3, 0.5),
            Vec3::ZERO,
            7,
        ));
        for _ in 0..60 {
            g.tick_world(step, &w, aside);
        }
        let lit = g.fire_cells();
        let all = g
            .effects
            .iter()
            .find_map(|e| match e {
                Effect::Fire(cells, ..) => Some(cells.len()),
                _ => None,
            })
            .unwrap();
        assert!(!lit.is_empty() && lit.len() < all, "{} sur {all}", lit.len());
        assert!(lit.iter().all(|(c, _)| c.x > 3.0), "{lit:?}");
        assert_eq!(g.flames().len(), lit.len());
        // La fumée partie (18 s), le feu d'un molotov lancé juste avant reprend là où elle
        // était.
        let mut h = Fps::new();
        h.spawn_test_smoke(Vec3::new(0.5, 11.5, 0.5), &w);
        for _ in 0..(13 * 60) {
            h.tick_world(step, &w, aside);
        }
        h.thrown.push(Thrown::new(
            Nade::Molotov,
            Vec3::new(0.5, 11.3, 0.5),
            Vec3::ZERO,
            7,
        ));
        for _ in 0..60 {
            h.tick_world(step, &w, aside);
        }
        assert!(h.fire_cells().is_empty(), "encore dans la fumée");
        for _ in 0..(5 * 60) {
            h.tick_world(step, &w, aside);
        }
        assert!(h.fire_cells().len() >= 15, "la fumée partie, il reprend");
    }

    /// (v372) RÈGLE DE VIENDAX : « si je meurs, les effets provoqués par les équipements d'un
    /// joueur doivent toujours être visibles » (avant : plus de fumigène après une mort) ;
    /// « ils disparaissent au bout de 5 minutes hors partie lancée, et en partie à la fin du
    /// round quand on réapparaît ».
    #[test]
    fn equipment_effects_outlive_a_death_and_last_five_minutes_or_a_round() {
        let w = stone_floor();
        let step = 1.0 / 60.0;
        let eye = Vec3::new(8.5, 12.62, 8.5);
        let mut f = Fps::new();
        f.spawn_test_smoke(Vec3::new(0.5, 11.5, 0.5), &w);
        f.spawn_test_fire(Vec3::new(-10.5, 11.5, -10.5), &w);
        f.spawn_test_blast(Vec3::new(4.5, 11.1, 4.5), &w, eye);
        f.spawn_test_traces(&w, eye, Vec3::new(0.0, -0.6, -0.8).normalize(), 2.0);
        f.thrown
            .push(Thrown::new(Nade::He, Vec3::new(2.5, 14.0, 2.5), Vec3::Y * 3.0, 7));
        for _ in 0..6 {
            f.update(step, &Controls::default(), &w, eye, 0.0, 0.0);
            f.tick_effects(step, &w);
        }
        let seen = |f: &Fps| {
            (
                f.smoke_volumes().len(),
                f.flames().len(),
                f.blasts(&w).len(),
                f.embers.len(),
                f.thrown.len(),
                f.decals().0.len(),
            )
        };
        let before = seen(&f);
        assert!(before.0 == 1 && before.1 > 10 && before.2 == 1 && before.3 > 30);
        assert!(before.4 == 1 && before.5 > 5, "{before:?}");
        // Mort (hors partie : `Session::die`) : vie et armes de départ, le monde intact.
        f.hp = 0;
        f.buy_nade(Nade::Flash);
        f.respawn();
        assert_eq!(f.hp, MAX_HP);
        assert_eq!(f.nades, [0; 5]);
        assert_eq!(seen(&f), before, "rien n'a disparu avec le joueur");
        // Réapparition seul pendant l'échauffement d'une partie : pareil.
        f.new_round(true, minelib_net::game::T, false);
        assert_eq!(seen(&f), before);
        // Hors partie lancée : les traces restent quatre minutes et demie, plus à cinq
        // minutes passées (le jeu appelle `expire_traces` tant qu'aucune manche ne se joue).
        let traces = before.5;
        for _ in 0..270 {
            f.tick_world(1.0, &w, eye);
            f.expire_traces();
        }
        assert!(f.decals().0.len() >= traces, "encore là à 4 min 30");
        for _ in 0..40 {
            f.tick_world(1.0, &w, eye);
            f.expire_traces();
        }
        assert_eq!(f.decals().0.len(), 0, "parties à 5 minutes");
        // En partie lancée : rien ne s'en va avec le temps (pas d'`expire_traces`), tout à la
        // nouvelle manche.
        f.spawn_test_smoke(Vec3::new(0.5, 11.5, 0.5), &w);
        f.spawn_test_traces(&w, eye, Vec3::new(0.0, -0.6, -0.8).normalize(), 2.0);
        for _ in 0..10 {
            f.tick_world(step, &w, eye);
        }
        assert!(seen(&f).0 == 1 && seen(&f).5 > 5);
        f.new_round(false, minelib_net::game::T, true);
        assert_eq!(seen(&f), (0, 0, 0, 0, 0, 0), "nouvelle manche : plus rien");
    }

    /// (v372) Hors du mode FPS, ce qui est dans le monde continue : une fumigène s'en va au
    /// bout de ses 18 secondes, une grenade en vol explose, sans blesser ni aveugler.
    #[test]
    fn world_effects_go_on_outside_fps_mode() {
        let w = stone_floor();
        let eye = Vec3::new(0.5, 12.62, 0.5);
        let mut f = Fps::new();
        f.spawn_test_smoke(Vec3::new(0.5, 11.5, 0.5), &w);
        f.thrown
            .push(Thrown::new(Nade::He, Vec3::new(1.5, 11.2, 0.5), Vec3::ZERO, 7));
        f.thrown
            .push(Thrown::new(Nade::Flash, Vec3::new(0.5, 12.6, -1.5), Vec3::ZERO, 7));
        for _ in 0..(3 * 60) {
            f.tick_world(1.0 / 60.0, &w, eye);
        }
        assert!(f.thrown.is_empty(), "elles ont éclaté");
        assert_eq!((f.hp, f.blind), (MAX_HP, 0.0), "sans blesser ni aveugler");
        assert_eq!(f.blasts(&w).len(), 1, "l'explosion de la grenade (sa fumée) encore là");
        assert_eq!(f.smoke_volumes().len(), 1);
        assert!(f.sounds.iter().any(|s| s.0 == Sfx::He));
        for _ in 0..(16 * 60) {
            f.tick_world(1.0 / 60.0, &w, eye);
        }
        assert!(f.smoke_volumes().is_empty() && f.blasts(&w).is_empty());
    }

    /// (v372) Une explosion : sa boule visible tout de suite, sa lumière un quart de seconde,
    /// ses éclats (incandescents, morceaux du sol) qui retombent et s'éteignent, son bruit
    /// qui arrive après elle (le temps du son), le grondement seul de loin.
    #[test]
    fn a_grenade_blast_has_embers_a_flash_of_light_and_a_delayed_sound() {
        let w = stone_floor();
        let at = Vec3::new(0.5, 11.1, 0.5);
        let mut f = Fps::new();
        f.spawn_test_blast(at, &w, at + Vec3::new(8.0, 1.5, 0.0));
        let b = f.blasts(&w);
        assert_eq!(b.len(), 1);
        assert!(b[0].kind == minelib_render::BLAST_HE && b[0].scale == 1.0);
        assert!((0.0..0.2).contains(&b[0].ground), "posée au sol : {}", b[0].ground);
        let mut lights = Vec::new();
        f.blast_lights(&mut lights);
        assert_eq!(lights.len(), 1);
        assert!(lights[0].intensity > 2.0 && !lights[0].shadows);
        let glow = f.embers.iter().filter(|e| e.glows).count();
        let chips = f.embers.len() - glow;
        assert!(glow >= 40 && chips >= 20, "{glow} éclats, {chips} morceaux");
        // À 8 blocs : un peu plus de deux centièmes de seconde de retard, le son de près.
        let s = *f.sounds.last().unwrap();
        assert_eq!(s.0, Sfx::He);
        assert!((s.1 - 8.14 / 343.0).abs() < 0.002, "retard {}", s.1);
        // La vue sursaute (à 8 blocs : à peine).
        assert!(f.punch.0 > 0.0 && f.punch.0 < 0.5);
        for _ in 0..30 {
            f.tick_world(1.0 / 60.0, &w, at + Vec3::Y * 30.0);
        }
        let mut lights = Vec::new();
        f.blast_lights(&mut lights);
        assert!(lights.is_empty(), "la lumière : un quart de seconde");
        assert!(f.embers.iter().all(|e| e.pos.y > 10.9), "aucun éclat sous le sol");
        for _ in 0..(2 * 60) {
            f.tick_world(1.0 / 60.0, &w, at + Vec3::Y * 30.0);
        }
        assert!(f.embers.is_empty());
        // De loin (60 blocs) : le grondement, près de deux dixièmes de seconde après.
        let mut g = Fps::new();
        g.spawn_test_blast(at, &w, at + Vec3::X * 60.0);
        let s = *g.sounds.last().unwrap();
        assert_eq!(s.0, Sfx::HeFar);
        assert!((s.1 - 60.0 / 343.0).abs() < 0.002);
        assert_eq!(g.punch, (0.0, 0.0));
    }
}
