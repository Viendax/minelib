//! Joueur : caméra à la première personne, déplacements, gravité et collisions
//! boîte englobante / voxels (résolues axe par axe).

use glam::{Mat4, Vec3};
use minelib_world::registry::{Fluid, Shape};
use minelib_world::World;

pub const HALF_WIDTH: f32 = 0.3;

/// Le joueur dont les pieds sont en `feet` est dans l'eau (pieds ou corps) : elle amortit
/// toute chute.
pub fn in_water(world: &World, feet: Vec3) -> bool {
    in_fluid(world, feet) == Some(Fluid::Water)
}

/// Fluide (eau ou lave, source ou qui coule) où baigne le joueur (pieds ou corps).
pub fn in_fluid(world: &World, feet: Vec3) -> Option<Fluid> {
    bath(world, feet, HEIGHT).map(|b| b.fluid)
}

/// (v185) Ce que le joueur a autour de lui dans un fluide (`updateFluidHeightAndDoFluidPushing`
/// de Minecraft) : le fluide (l'eau d'abord s'il y a les deux), sa profondeur au-dessus des
/// pieds, et la poussée du courant (moyenne des cases touchées ; affaiblie sous 0,4 bloc
/// de fond).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bath {
    pub fluid: Fluid,
    pub depth: f32,
    pub current: Vec3,
}

/// Fluide qui touche la boîte du joueur (pieds en `feet`, `height` de haut) sous sa surface
/// (hauteur de Minecraft : source 8/9, niveau n : n/9, pleine sous le même fluide).
pub fn bath(world: &World, feet: Vec3, height: f32) -> Option<Bath> {
    let e = 0.001;
    let min = Vec3::new(feet.x - HALF_WIDTH + e, feet.y + e, feet.z - HALF_WIDTH + e);
    let max = Vec3::new(
        feet.x + HALF_WIDTH - e,
        feet.y + height - e,
        feet.z + HALF_WIDTH - e,
    );
    let mut found: [Option<(f32, Vec3, u32)>; 2] = [None, None];
    for y in min.y.floor() as i32..=max.y.floor() as i32 {
        for z in min.z.floor() as i32..=max.z.floor() as i32 {
            for x in min.x.floor() as i32..=max.x.floor() as i32 {
                let Some((f, h)) = crate::fluids::surface(world, [x, y, z]) else {
                    continue;
                };
                let top = y as f32 + h;
                if top < min.y {
                    continue;
                }
                let slot = &mut found[(f == Fluid::Lava) as usize];
                let (depth, mut push, n) = slot.unwrap_or((0.0, Vec3::ZERO, 0));
                let depth = depth.max(top - min.y);
                let mut flow = crate::fluids::flow(world, [x, y, z]);
                if depth < 0.4 {
                    flow *= depth;
                }
                push += flow;
                *slot = Some((depth, push, n + 1));
            }
        }
    }
    let (i, (depth, push, n)) = found
        .iter()
        .enumerate()
        .find_map(|(i, s)| s.map(|s| (i, s)))?;
    Some(Bath {
        fluid: if i == 0 { Fluid::Water } else { Fluid::Lava },
        depth,
        current: push / n as f32,
    })
}

/// Nage (comme dans Minecraft, vitesses mesurées sur ses formules : vitesse × 0,8 par tick
/// dans l'eau, × 0,5 dans la lave) : 2 blocs/s dans l'eau (3,9 en courant : la nage
/// rapide), 0,8 dans la lave ; on y coule à 0,5 et 0,8 bloc/s ; Saut fait remonter
/// (3,5 dans l'eau, 0,8 dans la lave), Accroupi fait plonger (4,5 dans l'eau).
const SWIM_WATER: f32 = 2.0;
const SWIM_WATER_SPRINT: f32 = 3.9;
const SWIM_LAVA: f32 = 0.8;
const SWIM_UP_WATER: f32 = 3.5;
const SWIM_UP_LAVA: f32 = 0.8;
const DIVE_WATER: f32 = -4.5;
const SINK_WATER: f32 = -0.5;
const SINK_LAVA: f32 = -0.8;
/// Courant : ce qu'il ajoute à la vitesse (blocs/s), dans l'eau et dans la lave (0,014 et
/// 0,0023 bloc/tick² de Minecraft, avec leur freinage).
const CURRENT_WATER: f32 = 1.4;
const CURRENT_LAVA: f32 = 0.09;
/// Sous cette profondeur (blocs) et au sol, Saut est un vrai saut (on sort d'une flaque).
const SHALLOW: f32 = 0.4;
/// Contre un bord en nageant, si la place 0,6 bloc plus haut est libre (ni bloc ni
/// fluide) : élan vers le haut (0,3 bloc/tick de Minecraft) pour sortir de l'eau.
const LEDGE_BOOST: f32 = 6.0;
pub const HEIGHT: f32 = 1.8;
pub const EYE: f32 = 1.62;
/// (v378) Plafond du monde pour les joueurs (hauteur des pieds, en blocs) : celle que `/tp`
/// accepte au plus, dans le jeu et au relais. Le monde n'a des blocs que jusqu'à 512 ; monter
/// ne charge rien de plus (les chunks se chargent selon la distance à l'horizontale), mais
/// très haut la position perd en précision (un centimètre vers 100 000 blocs : l'image
/// tremblerait).
pub const CEILING: f32 = 4096.0;

const GRAVITY: f32 = 28.0;
const JUMP_SPEED: f32 = 8.6;
const WALK: f32 = 4.4;
const SPRINT: f32 = 6.6;
/// Accroupi : marche lente, on ne tombe pas des bords.
const SNEAK: f32 = 1.3;
/// Les yeux descendent de 30 cm accroupi.
pub const CROUCH_DROP: f32 = 0.3;
/// (v247) La posture accroupie change au moins de `DUCK_FINISH` × sa vitesse par seconde : la
/// fin n'est plus une approche sans fin (voir `step`).
const DUCK_FINISH: f32 = 0.25;
/// Mode FPS : marche (touche « Marcher ») à 62,5 % de la marche du mode Build (réduite de
/// 50 % puis augmentée de 25 %), course à 75 % du sprint.
pub const FPS_WALK: f32 = WALK * 0.5 * 1.25;
pub const FPS_SPRINT: f32 = SPRINT * 0.75;

/// Déplacements du mode FPS, façon Counter-Strike (moteur Source). Les valeurs sont les
/// réglages publics par défaut de CS:GO (`sv_accelerate`, `sv_friction`…) exprimés en
/// unités du moteur (1 unité = 1 pouce = 2,54 cm) puis converties en blocs (1 bloc = 1 m).
/// Les formules (friction, accélération au sol et en l'air) sont celles documentées par
/// la communauté (physique Quake/Source) ; le code est le nôtre.
pub mod cs {
    /// Blocs par unité Source.
    pub const UNIT: f32 = 0.0254;
    /// `sv_gravity` 800 u/s².
    pub const GRAVITY: f32 = 800.0 * UNIT;
    /// `sv_jump_impulse` 301,993 u/s : saut de 57 unités (1,45 bloc).
    pub const JUMP_IMPULSE: f32 = 301.993 * UNIT;
    /// `sv_accelerate` 5,5 et `sv_airaccelerate` 12.
    pub const ACCELERATE: f32 = 5.5;
    pub const AIR_ACCELERATE: f32 = 12.0;
    /// `sv_friction` 5,2 et `sv_stopspeed` 80 u/s. Nos vitesses de course étant plus
    /// basses que les 250 u/s de CS, `sv_stopspeed` garde la même proportion (32 % de la
    /// course) : sinon la friction l'emporterait sur l'accélération accroupi et on
    /// n'avancerait plus.
    pub const FRICTION: f32 = 5.2;
    pub const STOP_SPEED: f32 = super::FPS_SPRINT * 80.0 / 250.0;
    /// En l'air, la vitesse voulue est plafonnée à 30 u/s : c'est ce qui permet de
    /// gagner de la vitesse en tournant la souris du côté où l'on se décale (air strafe,
    /// bunny hop).
    pub const AIR_WISH_CAP: f32 = 30.0 * UNIT;
    /// Accroupi : 34 % de la vitesse de course.
    pub const DUCK_MULT: f32 = 0.34;
    /// Fatigue (`sv_staminamax` 80, `sv_staminajumpcost` 0,08, `sv_staminalandcost`
    /// 0,05, `sv_staminarecoveryrate` 60/s). Coûts proportionnels à la vitesse verticale
    /// en u/s ; la fatigue réduit le saut et ralentit au sol de `fatigue` %.
    pub const STAMINA_MAX: f32 = 80.0;
    pub const STAMINA_JUMP_COST: f32 = 0.08;
    pub const STAMINA_LAND_COST: f32 = 0.05;
    pub const STAMINA_RECOVERY: f32 = 60.0;
    /// Vitesse d'accroupissement : 8 au repos, −2 à chaque nouvel appui (accroupis
    /// répétés), reprise de 3 par seconde ; plus elle est basse, plus on s'accroupit
    /// lentement.
    pub const DUCK_SPEED_MAX: f32 = 8.0;
    pub const DUCK_SPEED_COST: f32 = 2.0;
    pub const DUCK_SPEED_MIN: f32 = 1.5;
    pub const DUCK_SPEED_RECOVERY: f32 = 3.0;
    /// Pas de temps du serveur de CS (64 ticks/s) : la fatigue au sol s'applique par tick.
    pub const TICK: f32 = 1.0 / 64.0;
}
/// Mode FPS, au sol, sans touche de direction : vitesse retirée par seconde en plus de la
/// friction (arrêt en un dixième de seconde au lieu d'un tiers).
const FPS_IDLE_BRAKE: f32 = 40.0;
/// Vol : freinage d'un axe du monde que la cible n'utilise plus (par seconde).
const FLY_BRAKE: f32 = 45.0;
const GROUND_BRAKE: f32 = 30.0;
/// En l'air, sans touche : l'élan qu'on n'a pas demandé au clavier (saut depuis une
/// échelle, poussée) se garde un peu.
const AIR_BRAKE: f32 = 9.0;
/// (v172) Une direction qu'on vient de lâcher (avancer, ou de côté), qu'une autre touche
/// reste tenue ou non, s'arrête comme au sol, même en plein saut, pendant au plus
/// `RELEASED_S` secondes. Avant, en l'air, on continuait 0,6 à 0,7 bloc après avoir lâché
/// (« j'avançais alors que j'avais arrêté »).
const RELEASED_BRAKE: f32 = GROUND_BRAKE;
const RELEASED_S: f32 = 1.0;
const FLY: f32 = 12.0;
const FLY_SPRINT: f32 = 30.0;
/// Prise de vitesse en vol (blocs/s²). Sans cette limite, un appui d'un dixième de
/// seconde en courant faisait déjà un bloc et demi, et deux dixièmes quatre blocs :
/// impossible de s'avancer un peu vers un mur sans le percuter. Avec elle, un appui bref
/// fait un tiers de bloc, 0,2 s font 1,2 bloc, et la pleine vitesse vient en une
/// demi-seconde.
const FLY_ACCEL: f32 = 60.0;
/// Journal des arrêts : à pied, seul ce qui dépasse cette hauteur au-dessus des pieds est
/// compté comme un mur devant le joueur (le reste se monte ou se saute).
const WALL_FROM: f32 = 1.5;
/// Tolérance de contact (erreurs d'arrondi) : en deçà, deux faces se touchent sans se
/// recouvrir.
const TOUCH: f32 = 1e-4;
/// Hauteur franchie sans sauter (dalles, marches d'escalier).
const STEP_HEIGHT: f32 = 0.6;
/// Vitesse sur une échelle : celle de CS (`MAX_CLIMB_SPEED` 200 u/s, soit 5,08 blocs/s,
/// dans les mêmes unités que la gravité et le saut).
const LADDER_SPEED: f32 = 200.0 * cs::UNIT;
/// Temps pour atteindre la pleine vitesse sur une échelle (s) : presque immédiat, comme
/// dans CS.
const LADDER_RAMP: f32 = 0.15;
/// Vitesse accroupi sur une échelle (blocs/s) : bien sous le seuil du bruit.
const LADDER_SNEAK_SPEED: f32 = 1.3;
/// Vitesse verticale gardée en quittant l'échelle par le haut (presque pas de saut).
const LADDER_TOP_POP: f32 = 1.0;

/// Vitesse verticale sur une échelle à partir de laquelle elle fait du bruit (à fond).
pub const LADDER_NOISY: f32 = LADDER_SPEED * 0.95;
/// Hauteur grimpée entre deux bruits d'échelle (un barreau sur deux). (v236) « Le bruit
/// des échelles doit se jouer deux fois moins vite entre chaque coup » : un bloc (avant :
/// un demi), pour soi comme pour les autres joueurs.
pub const LADDER_RUNG: f32 = 1.0;

#[derive(Clone)]
pub struct Player {
    /// Position des pieds (centre de la base de la boîte).
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
    pub on_ground: bool,
    /// 0 = debout, 1 = accroupi (transition douce).
    pub crouch: f32,
    /// Spectateur : traverse les blocs.
    pub noclip: bool,
    /// Mode FPS : fatigue des jambes (0..80, voir [`cs`]).
    pub stamina: f32,
    /// Mode FPS : vitesse d'accroupissement (8 = reposé).
    pub duck_speed: f32,
    /// Mode FPS : appui sur saut encore valable (s) ; il faut réappuyer pour ressauter.
    jump_buffer: f32,
    sneak_was_held: bool,
    /// Mode FPS : vitesse permise par ce qu'on tient, en unités de CS (250 : couteau,
    /// 215 : AK-47, 200 : AWP, 100 : AWP à la lunette…). 0 : 250.
    pub carry: u8,
    /// Les autres joueurs, solides : on ne les traverse pas, on peut monter sur une tête.
    /// À remplir avant chaque pas (vide : personne).
    pub others: Vec<Other>,
    /// (v500) Les autres joueurs ne comptent que par le dessus de leur tête : on les traverse,
    /// mais on tient debout sur leur crâne, avec les mêmes règles (le troisième d'une pile
    /// glisse et ne peut pas sauter de là). « En /gm 1, pas de hitbox par contre on peut monter
    /// sur le crâne des autres avec les mêmes règles » (Viendax, 12 décembre).
    pub heads_only: bool,
    /// Boîtes solides en plus des blocs (hitbox des écrans vidéo) : coins min et max.
    pub solids: Vec<(Vec3, Vec3)>,
    /// (v500) Les corps des Évidés proches (coins min et max), solides comme les écrans : « il
    /// doit avoir une hitbox et moi aussi, pour qu'on ne se traverse pas mutuellement »
    /// (Viendax, 12 décembre). À remplir avant chaque pas.
    pub mobs: Vec<(Vec3, Vec3)>,
    /// Atterri sur un joueur déjà perché sur un autre : on glisse de sa tête (son centre).
    slide: Option<Vec3>,
    /// Accroché à une échelle (pas de chute : on y monte et descend).
    pub on_ladder: bool,
    /// Fluide où l'on nage (eau, lave).
    pub swimming: Option<Fluid>,
    /// (v172) Directions lâchées (avancer/reculer, puis de côté) pendant qu'une autre
    /// touche de déplacement reste tenue : direction (horizontale, dans le monde, au moment
    /// du relâchement) et temps restant. La vitesse dans cette direction s'arrête comme si
    /// tout était lâché : avant, elle s'éteignait au rythme de la conduite (en l'air, 0,7
    /// bloc de plus ; en vol, jusqu'à 4,5 blocs).
    released: [Option<(Vec3, f32)>; 2],
    /// Avancer et côté demandés au pas d'avant.
    last_axes: (f32, f32),
    /// (v185) Arrêté par un mur à l'horizontale pendant ce pas.
    bumped: bool,
    /// (v254) Ce qui reste du déplacement voulu et que la position (f32) n'a pas pu faire :
    /// loin du centre du monde, elle ne vaut qu'à 4 mm près (40 000 blocs), 3 cm (400 000) ;
    /// un petit pas (accroupi, à 300 images par seconde) s'y arrondissait à rien ou au double.
    /// Rendu au pas suivant : la vitesse reste juste partout.
    rest: glam::DVec3,
}

/// Un autre joueur, vu comme un obstacle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Other {
    /// Ses pieds.
    pub feet: Vec3,
    /// Il est lui-même sur la tête d'un joueur (debout dessus, ou en l'air juste au-dessus) :
    /// personne ne tient sur la sienne.
    pub stacked: bool,
}

/// (v495) Jusqu'où au-dessus de la tête d'un joueur on compte encore comme « perché » sur
/// lui (blocs) : un saut depuis sa tête (1,5 bloc avec les jambes repliées), et un peu de
/// marge.
const PERCH_ABOVE: f32 = 1.6;

/// Les pieds `f` sont sur la tête du joueur aux pieds `g` : posés dessus (à 5 cm près), ou
/// (v495) en l'air juste au-dessus, comme pendant un saut depuis sa tête. Avant, seulement
/// posés dessus : un troisième qui tombait sur un deuxième en plein saut (au-dessus de la
/// tête du premier) y tenait debout, et pouvait sauter de là.
fn perched(f: Vec3, g: Vec3) -> bool {
    let up = f.y - (g.y + HEIGHT);
    up > -0.05
        && up < PERCH_ABOVE
        && (f.x - g.x).abs() < 2.0 * HALF_WIDTH
        && (f.z - g.z).abs() < 2.0 * HALF_WIDTH
}

/// Obstacles que forment les joueurs aux pieds `feet` (les autres que soi, vivants).
pub fn others_from(feet: &[Vec3]) -> Vec<Other> {
    feet.iter()
        .enumerate()
        .map(|(i, &f)| Other {
            feet: f,
            stacked: feet
                .iter()
                .enumerate()
                .any(|(j, &g)| j != i && perched(f, g)),
        })
        .collect()
}

/// Vitesse à laquelle on glisse de la tête d'un joueur déjà perché (blocs/s).
const SLIDE: f32 = 3.5;

/// Intention de déplacement pour une image (indépendante du clavier).
#[derive(Default, Clone, Copy)]
pub struct MoveInput {
    pub forward: f32, // -1..1
    pub strafe: f32,  // -1..1 (positif = droite)
    pub up: f32,      // vol : -1..1
    pub jump: bool,
    pub sprint: bool,
    pub sneak: bool,
    /// Saut appuyé à cette image (pas seulement maintenu) : le mode FPS demande un nouvel
    /// appui pour chaque saut (espace ou molette, comme dans CS).
    pub jump_pressed: bool,
    /// Mode FPS : déplacements façon Counter-Strike (voir [`cs`]).
    pub fps: bool,
}

impl Player {
    pub fn new(pos: Vec3) -> Self {
        Self {
            pos,
            vel: Vec3::ZERO,
            yaw: 0.0,
            pitch: -0.25,
            flying: false,
            on_ground: false,
            crouch: 0.0,
            noclip: false,
            stamina: 0.0,
            duck_speed: cs::DUCK_SPEED_MAX,
            jump_buffer: 0.0,
            sneak_was_held: false,
            others: Vec::new(),
            heads_only: false,
            solids: Vec::new(),
            mobs: Vec::new(),
            slide: None,
            on_ladder: false,
            swimming: None,
            carry: 250,
            released: [None, None],
            last_axes: (0.0, 0.0),
            bumped: false,
            rest: glam::DVec3::ZERO,
        }
    }

    /// (v183) Freine comme au sol ce qui dépasse, vers l'avant, `factor` fois la vitesse de
    /// marche (voir `crate::keycomp` : « courir » vient d'être lâchée, la touche « avancer »
    /// traîne peut-être). Sans cela l'élan de la course se perdait doucement et faisait à lui
    /// seul 0,4 bloc de trop. Pas en vol (la vitesse n'y dépasse jamais celle demandée).
    pub fn brake_forward(&mut self, factor: f32, dt: f32) {
        if self.flying || self.noclip {
            return;
        }
        let nominal = if self.crouch > 0.5 { SNEAK } else { WALK };
        let (sy, cy) = self.yaw.sin_cos();
        let along = self.vel.x * sy - self.vel.z * cy;
        let over = along - nominal * factor;
        if over > 0.0 {
            let cut = over * (dt * GROUND_BRAKE).min(1.0);
            self.vel.x -= sy * cut;
            self.vel.z += cy * cut;
        }
    }

    /// (v181) Rend au joueur un déplacement qu'il n'a pas voulu (voir `crate::keycomp`) :
    /// `lift` vers le haut d'abord (il est tombé d'un bord), puis `back` à l'horizontale,
    /// avec les collisions.
    pub fn nudge(&mut self, world: &World, back: Vec3, lift: f32) {
        if self.noclip {
            self.pos += Vec3::new(back.x, lift, back.z);
            return;
        }
        if lift > 0.0 {
            self.move_axis(world, 1, lift);
            self.vel.y = self.vel.y.max(0.0);
        }
        // (v209) Debout sur quelque chose (bloc, télé, joueur) : le retour ne le fait jamais
        // tomber, il s'arrête au bord comme un joueur accroupi. (Ramené au-delà du bord de la
        // télé sur laquelle il se tenait, il tombait.)
        let guard = lift <= 0.0 && self.on_ground && !self.flying;
        for axis in [0, 2] {
            let before = self.pos;
            self.move_axis(world, axis, back[axis]);
            if guard && !self.supported(world) {
                // La plus grande part du retour qui le laisse sur ses pieds.
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..8 {
                    let mid = (lo + hi) / 2.0;
                    self.pos = before;
                    self.move_axis(world, axis, back[axis] * mid);
                    if self.supported(world) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                self.pos = before;
                self.move_axis(world, axis, back[axis] * lo);
            }
        }
    }

    /// (v209) Y aurait-il un appui sous ses pieds s'il était en `at` ?
    pub fn supported_at(&mut self, world: &World, at: Vec3) -> bool {
        let saved = self.pos;
        self.pos = at;
        let s = self.supported(world);
        self.pos = saved;
        s
    }

    /// (v209) Mode FPS, au sol : distance (blocs) parcourue avant l'arrêt en lâchant tout,
    /// depuis la vitesse `speed` (friction de CS et freinage sans touche, voir `update`).
    pub fn fps_stop_distance(speed: f32, dt: f32) -> f32 {
        let (mut v, mut d) = (speed.max(0.0), 0.0);
        for _ in 0..256 {
            if v < 0.1 * cs::UNIT {
                break;
            }
            let drop = v.max(cs::STOP_SPEED) * cs::FRICTION * dt;
            v = (v - drop).max(0.0);
            v = (v - FPS_IDLE_BRAKE * dt).max(0.0);
            d += v * dt;
        }
        d
    }

    /// Note les directions qui viennent d'être lâchées (voir `released`), et oublie celles
    /// dont la touche est de nouveau tenue.
    fn note_released(&mut self, m: &MoveInput, fwd: Vec3, right: Vec3) {
        let axes = [(m.forward, self.last_axes.0, fwd), (m.strafe, self.last_axes.1, right)];
        for (i, (now, was, dir)) in axes.into_iter().enumerate() {
            if now != 0.0 {
                self.released[i] = None;
            } else if was != 0.0 {
                self.released[i] = Some((dir * was.signum(), RELEASED_S));
            }
        }
        self.last_axes = (m.forward, m.strafe);
    }

    /// Arrête, au rythme `brake` (par seconde), la vitesse horizontale dans les directions
    /// lâchées, au-delà de ce que demande encore `target`.
    fn brake_released(&mut self, target: Vec3, brake: f32, dt: f32) {
        let k = (dt * brake).min(1.0);
        for slot in &mut self.released {
            let Some((d, left)) = slot.as_mut() else {
                continue;
            };
            let excess = self.vel.x * d.x + self.vel.z * d.z - (target.x * d.x + target.z * d.z);
            if excess > 0.0 {
                self.vel.x -= d.x * excess * k;
                self.vel.z -= d.z * excess * k;
            }
            *left -= dt;
            if *left <= 0.0 || excess <= 0.05 {
                *slot = None;
            }
        }
    }

    /// État du déplacement pour le réseau (de quoi reprendre la simulation à l'identique).
    pub fn net_state(&self) -> minelib_net::game::SimState {
        minelib_net::game::SimState {
            pos: self.pos.to_array(),
            vel: self.vel.to_array(),
            on_ground: self.on_ground,
            crouch: self.crouch,
            stamina: self.stamina,
            duck_speed: self.duck_speed,
            jump_buffer: self.jump_buffer,
            sneak_held: self.sneak_was_held,
            carry: self.carry,
        }
    }

    pub fn set_net_state(&mut self, s: &minelib_net::game::SimState) {
        self.pos = Vec3::from(s.pos);
        self.vel = Vec3::from(s.vel);
        self.on_ground = s.on_ground;
        self.crouch = s.crouch;
        self.stamina = s.stamina;
        self.duck_speed = s.duck_speed;
        self.jump_buffer = s.jump_buffer;
        self.sneak_was_held = s.sneak_held;
        if s.carry != 0 {
            self.carry = s.carry;
        }
    }

    pub fn eye(&self) -> Vec3 {
        self.pos + Vec3::Y * (EYE - CROUCH_DROP * self.crouch)
    }

    pub fn look_dir(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(sy * cp, sp, -cy * cp)
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_to_rh(self.eye(), self.look_dir(), Vec3::Y)
    }

    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw + dx).rem_euclid(std::f32::consts::TAU);
        self.pitch = (self.pitch - dy).clamp(-1.55, 1.55);
    }

    /// La boîte du joueur recouvre-t-elle le bloc (x, y, z) ?
    pub fn overlaps_block(&self, b: [i32; 3]) -> bool {
        let (min, max) = self.bounds();
        let bmin = Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32);
        let bmax = bmin + Vec3::ONE;
        min.x < bmax.x
            && max.x > bmin.x
            && min.y < bmax.y
            && max.y > bmin.y
            && min.z < bmax.z
            && max.z > bmin.z
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let h = Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH);
        (self.pos - h, self.pos + h + Vec3::Y * self.height())
    }

    /// (v179) Hauteur de la boîte du joueur : 1,8 bloc debout, 1,5 accroupi (la tête
    /// descend avec les yeux), dans tous les modes : accroupi, on passe sous 1,5 bloc.
    pub fn height(&self) -> f32 {
        HEIGHT - CROUCH_DROP * self.crouch.clamp(0.0, 1.0)
    }

    /// (v179) Place libre au-dessus des pieds (au plus `HEIGHT`) : jusqu'au premier bloc ou
    /// écran au-dessus d'eux, dans l'emprise du joueur. Sous un plafond bas, on reste
    /// accroupi tant qu'elle manque pour se relever.
    fn headroom(&self, world: &World) -> f32 {
        let h = Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH);
        let (pmin, pmax) = (self.pos - h, self.pos + h + Vec3::Y * HEIGHT);
        let mut top = pmax.y;
        let mut consider = |bmin: Vec3, bmax: Vec3| {
            let side = [0, 2]
                .into_iter()
                .all(|k| pmin[k] < bmax[k] - TOUCH && pmax[k] > bmin[k] + TOUCH);
            // Au-dessus des pieds : pas le sol, ni ce sur quoi l'on se tient.
            if side && bmin.y > self.pos.y + TOUCH && bmin.y < top {
                top = bmin.y;
            }
        };
        let lo = pmin.floor().as_ivec3();
        let hi = (pmax - Vec3::splat(TOUCH)).floor().as_ivec3();
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    for (bmin, bmax) in collision_boxes(world, x, y, z) {
                        consider(bmin, bmax);
                    }
                }
            }
        }
        for &(bmin, bmax) in &self.solids {
            consider(bmin, bmax);
        }
        top - self.pos.y
    }

    /// Échelle (ou liane, même physique) touchée (côté du mur où elle est accrochée : 0 +X, 1 −X, 4 +Z, 5 −Z) : il
    /// faut être contre sa planche, pas seulement dans sa case.
    /// Renvoie aussi si l'on touche sa planche (on n'y monte que là) ; sinon on est
    /// seulement dans la moitié de sa case côté mur, où l'on ne tombe pas.
    fn ladder(&self, world: &World, fps: bool) -> Option<(u8, bool)> {
        let (min0, max0) = self.bounds();
        let mut held = None;
        // Moitié de la case côté mur (on y reste accroché, on peut y descendre).
        let lo = min0.floor().as_ivec3();
        let hi = (max0 - Vec3::splat(TOUCH)).floor().as_ivec3();
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    let def = world.get(x, y, z).def();
                    let Some(side) = climbable(&def.key, fps) else {
                        continue;
                    };
                    let Ok(side) = side.parse::<u8>() else {
                        continue;
                    };
                    let o = Vec3::new(x as f32, y as f32, z as f32);
                    let (a, b) = match side {
                        0 => (Vec3::new(0.5, 0.0, 0.0), Vec3::ONE),
                        1 => (Vec3::ZERO, Vec3::new(0.5, 1.0, 1.0)),
                        4 => (Vec3::new(0.0, 0.0, 0.5), Vec3::ONE),
                        _ => (Vec3::ZERO, Vec3::new(1.0, 1.0, 0.5)),
                    };
                    let (a, b) = (o + a, o + b);
                    if min0.x < b.x
                        && max0.x > a.x
                        && min0.y < b.y
                        && max0.y > a.y
                        && min0.z < b.z
                        && max0.z > a.z
                    {
                        held = Some(side);
                    }
                }
            }
        }
        let (min, max) = (min0, max0);
        let pad = Vec3::new(0.02, 0.0, 0.02);
        let (min, max) = (min - pad, max + pad);
        let lo = min.floor().as_ivec3();
        let hi = (max - Vec3::splat(TOUCH)).floor().as_ivec3();
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    let def = world.get(x, y, z).def();
                    let Some(side) = climbable(&def.key, fps) else {
                        continue;
                    };
                    let o = Vec3::new(x as f32, y as f32, z as f32);
                    let touches = def.boxes().iter().any(|(a, b)| {
                        let a = o + Vec3::new(a[0] as f32, a[1] as f32, a[2] as f32) / 16.0;
                        let b = o + Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32) / 16.0;
                        min.x < b.x
                            && max.x > a.x
                            && min.y < b.y
                            && max.y > a.y
                            && min.z < b.z
                            && max.z > a.z
                    });
                    if touches {
                        return side.parse().ok().map(|s| (s, true));
                    }
                }
            }
        }
        held.map(|s| (s, false))
    }

    /// Un pas du joueur. (v378) « Je peux mettre un plafond de vol si tu veux » — « oui » :
    /// personne ne monte plus haut que `CEILING`, en volant, en mode fantôme ou autrement ; on
    /// y reste, libre d'aller de côté et de redescendre.
    pub fn update(&mut self, world: &World, m: &MoveInput, dt: f32) {
        self.step(world, m, dt);
        if self.pos.y > CEILING {
            self.pos.y = CEILING;
            self.vel.y = self.vel.y.min(0.0);
            self.rest.y = 0.0;
        }
    }

    fn step(&mut self, world: &World, m: &MoveInput, dt: f32) {
        // Vitesse verticale d'avant ce pas (sur une échelle, la gravité n'y est pas).
        let vy0 = self.vel.y;
        let v0 = self.vel;
        let (sy, cy) = self.yaw.sin_cos();
        let fwd = Vec3::new(sy, 0.0, -cy);
        let right = Vec3::new(cy, 0.0, sy);
        let mut wish = fwd * m.forward + right * m.strafe;
        if wish.length_squared() > 1.0 {
            wish = wish.normalize();
        }
        self.note_released(m, fwd, right);

        // (v309) « Collé contre le sol, le sneak doit rester en sneak en fly » : en vol, posé sur
        // le sol avec *Accroupi* tenu, on est accroupi comme à pied (posture, vitesse, bord qui
        // retient) ; en l'air, *Accroupi* reste la descente. (Pas de vol en mode FPS : rien
        // n'y change.)
        // Posé : touché au pas d'avant, ou le sol à moins d'un centième de bloc (en vol, la
        // vitesse vers le bas repart de zéro à chaque contact : le pas suivant peut être trop
        // court pour toucher).
        let landed = self.flying
            && m.sneak
            && !self.noclip
            && (self.on_ground || self.support_within(world, 0.01));
        let crouching = m.sneak && (!self.flying || landed);
        let fps = m.fps && !self.flying && !self.noclip;
        let duck_rate = if fps { self.duck_speed * 1.5 } else { 12.0 };
        let target = if crouching { 1.0 } else { 0.0 };
        let crouch_before = self.crouch;
        // (v247) « La toute fin de l'animation pour se mettre accroupi est trop longue pour
        // passer vite sous 1,5 bloc quand on est collé » (et en mode FPS « aussi lent ») : la
        // descente suivait la cible de plus en plus lentement, sans jamais l'atteindre ; la
        // boîte n'arrivait à 1,5 bloc qu'au bout d'une demi-seconde. Elle ne va plus moins vite
        // que le quart de sa vitesse de départ : accroupi en 0,2 s (0,48 avant).
        let gap = target - self.crouch;
        let step = gap * (dt * duck_rate).min(1.0);
        let least = duck_rate * DUCK_FINISH * dt;
        self.crouch += if step.abs() < least {
            gap.clamp(-least, least)
        } else {
            step
        };
        // (v209) Saut accroupi dans tous les modes de jeu (avant : en mode FPS seulement).
        // Hors mode FPS, pas dans l'eau ni sur une échelle (accroupi, on y descend ou on s'y
        // tient : les jambes n'ont pas à remonter).
        let tuck =
            !self.flying && !self.noclip && (fps || (self.swimming.is_none() && !self.on_ladder));
        // (v179) Se relever sous un plafond bas : on reste accroupi tant que la place
        // manque (accroupi, la boîte fait 1,5 bloc). En l'air, ce sont les jambes qui se
        // déplient (plus bas).
        if self.crouch < crouch_before && !self.noclip && (self.on_ground || !tuck) {
            let room = self.headroom(world);
            let need = ((HEIGHT - room) / CROUCH_DROP).clamp(0.0, 1.0);
            self.crouch = self.crouch.max(need.min(crouch_before));
        }
        // Saut accroupi : s'accroupir en l'air replie les jambes, les pieds montent
        // d'autant que la vue descend (la vue ne bouge pas) ; se relever en l'air les
        // redescend. Saut (1,45 bloc) + jambes repliées : on atteint 1,5 bloc.
        if tuck && !self.on_ground {
            let lift = CROUCH_DROP * (self.crouch - crouch_before);
            self.move_axis(world, 1, lift);
            self.slide = None;
        }

        if self.flying {
            // (v309) Accroupi au sol (ci-dessus) : à la vitesse accroupie.
            let speed = if crouching {
                SNEAK
            } else if m.sprint {
                FLY_SPRINT
            } else {
                FLY
            };
            let target = wish * speed + Vec3::Y * m.up * speed;
            if target == Vec3::ZERO {
                // Plus aucune touche de déplacement : arrêt sur place, sans distance de
                // freinage (à 20 blocs/s, le freinage faisait encore un demi-bloc : assez
                // pour finir dans le mur devant lequel on venait de lâcher les touches).
                self.vel = Vec3::ZERO;
            } else {
                let before = self.vel.length();
                for a in 0..3 {
                    let k = if target[a] == 0.0 { FLY_BRAKE } else { 10.0 };
                    self.vel[a] += (target[a] - self.vel[a]) * (dt * k).min(1.0);
                    if target[a] == 0.0 && self.vel[a].abs() < 0.05 {
                        self.vel[a] = 0.0;
                    }
                }
                // (v172) Une direction lâchée pendant qu'une autre touche reste tenue
                // s'arrête net, comme quand tout est lâché. Avant, chaque axe du monde
                // suivait sa cible à 10 par seconde : « avancer » lâchée en gardant « de
                // côté », on continuait jusqu'à 4,5 blocs.
                self.brake_released(target, f32::INFINITY, dt);
                // La vitesse ne grandit pas plus vite que `FLY_ACCEL` (changer de
                // direction reste immédiat), et ne dépasse jamais celle demandée :
                // « courir » lâchée, on retombe tout de suite à la vitesse normale (si
                // « avancer » est lâchée un instant après, c'est autant de chemin en
                // moins parcouru entre-temps).
                let most = (before + FLY_ACCEL * dt).min(target.length());
                let now = self.vel.length();
                if now > most {
                    self.vel *= most / now;
                }
            }
        } else if fps {
            self.cs_move(m, wish, dt);
        } else {
            let speed = if crouching {
                SNEAK
            } else if m.sprint {
                SPRINT
            } else {
                WALK
            };
            let target = wish * speed;
            // Touches relâchées : on s'arrête net (au sol comme en l'air), sans continuer
            // sur son élan.
            let idle = wish.length_squared() == 0.0;
            let control = match (self.on_ground, idle) {
                (true, false) => 14.0,
                (true, true) => GROUND_BRAKE,
                (false, false) => 3.0,
                (false, true) => AIR_BRAKE,
            };
            let k = (dt * control).min(1.0);
            self.vel.x += (target.x - self.vel.x) * k;
            self.vel.z += (target.z - self.vel.z) * k;
            // Une direction qu'on vient de lâcher s'arrête comme au sol, même en l'air et
            // même si une autre touche reste tenue.
            self.brake_released(target, RELEASED_BRAKE, dt);
            if idle && self.vel.x.hypot(self.vel.z) < 0.05 {
                self.vel.x = 0.0;
                self.vel.z = 0.0;
            }
            self.vel.y -= GRAVITY * dt;
            self.vel.y = self.vel.y.max(-60.0);
            if m.jump && self.on_ground {
                self.vel.y = JUMP_SPEED;
            }
        }
        // Dans l'eau ou la lave : on nage.
        self.swimming = None;
        let mut swims = false;
        if !self.flying && !self.noclip {
            if let Some(b) = bath(world, self.pos, self.height()) {
                let f = b.fluid;
                self.swimming = Some(f);
                let sink = match f {
                    Fluid::Water => SINK_WATER,
                    Fluid::Lava => SINK_LAVA,
                };
                if fps {
                    // Mode FPS : l'eau ne ralentit pas et l'on n'y nage pas (on y marche et
                    // l'on y saute comme ailleurs), mais elle arrête toujours une chute : on
                    // n'y descend pas plus vite qu'on y coule.
                    if vy0 < sink {
                        let k = (dt * 8.0).min(1.0);
                        self.vel.y = vy0 + (sink - vy0) * k;
                    }
                } else {
                    swims = true;
                    self.swim(&b, wish, m, v0, vy0, dt);
                }
            }
        }
        // Échelle (comme dans CS) : vers l'avant on monte, ou on descend en regardant vers
        // le bas ; sans rien, on reste accroché ; un saut nous en décroche.
        let was_on_ladder = self.on_ladder;
        self.on_ladder = false;
        if !self.flying && !self.noclip {
            let wall_of = |side: u8| match side {
                0 => Vec3::X,
                1 => -Vec3::X,
                4 => Vec3::Z,
                _ => -Vec3::Z,
            };
            // Sur l'échelle la vitesse verticale est nulle au repos : le sol se cherche juste
            // sous les pieds.
            let grounded = self.on_ground || self.support_within(world, 0.02);
            // Projeté loin de l'échelle (on vient d'en sauter) : elle ne nous rattrape pas.
            let ladder = self
                .ladder(world, fps)
                .filter(|&(side, _)| grounded || v0.dot(-wall_of(side)) < 1.5);
            if let Some((side, touching)) = ladder {
                let wall = wall_of(side);
                if m.jump_pressed {
                    // Sauter de l'échelle : projeté en arrière avec la force d'un saut (un peu
                    // vers le haut), rien ne nous retient.
                    let jump = if fps { cs::JUMP_IMPULSE } else { JUMP_SPEED };
                    self.vel = -wall * jump + Vec3::Y * jump * 0.35;
                } else {
                    self.on_ladder = true;
                    let down = self.pitch < -0.35;
                    let climb = if m.forward == 0.0 {
                        0.0
                    } else if down {
                        -m.forward.signum()
                    } else {
                        m.forward.signum()
                    };
                    // On ne monte que contre la planche ; à côté, on peut descendre.
                    let climb = if touching { climb } else { climb.min(0.0) };
                    // S'éloigner du mur (dos à l'échelle, on avance) : on descend en restant
                    // accroché jusqu'au sol, on ne se décolle pas de l'échelle en l'air.
                    // Au sol, on s'en va librement : on ne remonte pas l'échelle en
                    // s'en éloignant.
                    let away = wish.dot(-wall);
                    let leaving = away > 0.3;
                    let climb = match (leaving, grounded) {
                        (true, false) => -1.0,
                        (true, true) => 0.0,
                        _ => climb,
                    };
                    let free = grounded && climb <= 0.0;
                    // Accroupi : plus lent (et silencieux, voir `ladder_noise`).
                    let cap = if m.sneak {
                        LADDER_SNEAK_SPEED
                    } else {
                        LADDER_SPEED
                    };
                    let target = if climb < 0.0 && grounded {
                        0.0
                    } else {
                        climb * cap
                    };
                    // On prend de la vitesse : la pleine vitesse en LADDER_RAMP secondes.
                    let step = LADDER_SPEED / LADDER_RAMP * dt;
                    // En arrivant sur l'échelle en tombant : arrêté net ; en sautant dessus avec
                    // de l'élan : l'élan passe dans la montée.
                    let from = if was_on_ladder {
                        vy0.clamp(-cap, cap)
                    } else if !grounded && vy0 > 0.0 {
                        let run = Vec3::new(v0.x, 0.0, v0.z).length();
                        vy0.max(run).clamp(0.0, cap)
                    } else {
                        vy0.clamp(0.0, cap)
                    };
                    self.vel.y = from + (target - from).clamp(-step, step);
                    // Au sol : appuyé dessus (le pas suivant sait qu'on y est, et on y marche
                    // avec l'adhérence du sol).
                    if free {
                        self.vel.y = self.vel.y.min(-0.5);
                    }
                    // À l'horizontale, on suit les touches comme au sol (sans glisser : immobile
                    // sur l'échelle, on ne bouge pas), sans jamais s'écarter du mur en l'air.
                    let mut flat_wish = wish * cap;
                    if free {
                        // Au sol sans monter : on marche comme d'habitude (vitesse comprise).
                        flat_wish = Vec3::new(self.vel.x, 0.0, self.vel.z);
                    }
                    if !grounded {
                        flat_wish -= -wall * flat_wish.dot(-wall).max(0.0);
                    }
                    let k = (dt * 14.0).min(1.0);
                    self.vel.x += (flat_wish.x - self.vel.x) * k;
                    self.vel.z += (flat_wish.z - self.vel.z) * k;
                    if !grounded {
                        let out = Vec3::new(self.vel.x, 0.0, self.vel.z).dot(-wall).max(0.0);
                        self.vel -= -wall * out;
                    }
                    let flat = Vec3::new(self.vel.x, 0.0, self.vel.z);
                    if !free && flat.length() > cap {
                        let f = flat.normalize() * cap;
                        self.vel.x = f.x;
                        self.vel.z = f.z;
                    }
                }
            }
        }
        // Sortie par le haut de l'échelle : on arrive sur le palier sans être projeté en
        // l'air par la vitesse de montée.
        if was_on_ladder && !self.on_ladder && !m.jump_pressed && self.swimming.is_none() {
            self.vel.y = self.vel.y.min(LADDER_TOP_POP);
        }
        let fall_speed = -self.vel.y;
        let crouching = crouching && !fps;

        // (v254) Le pas que la position peut faire : le reste d'avant compris, arrondi à ce
        // qu'un f32 sait représenter ici ; ce qui manque attend le pas suivant (`settle_rest`).
        // (v258) Pas en mode FPS : une partie y est rejouée à l'identique chez l'hôte, ses
        // invités et le vérificateur, depuis l'état envoyé (`net_state`), qui n'a pas ce
        // reste. Il faisait différer de temps en temps un pas d'un dernier chiffre, puis un
        // joueur au bord d'un bloc, une balle touchée ou manquée : le vérificateur trouvait
        // de fausses preuves contre un hôte honnête. Le pas y est celui d'avant la v254.
        let start = self.pos;
        let target = (!fps).then(|| start.as_dvec3() + self.rest + (self.vel * dt).as_dvec3());
        let delta = target.map_or(self.vel * dt, |t| t.as_vec3() - start);
        if fps {
            self.rest = glam::DVec3::ZERO;
        }
        if self.noclip {
            self.pos += delta;
            self.on_ground = false;
            if let Some(t) = target {
                self.settle_rest(start, t);
            }
            return;
        }
        // Petits pas pour ne jamais traverser un bloc à grande vitesse.
        let steps = (delta.abs().max_element() / 0.4).ceil().max(1.0) as usize;
        let step = delta / steps as f32;
        let was_on_ground = self.on_ground;
        self.on_ground = false;
        self.bumped = false;
        for _ in 0..steps {
            for axis in [1, 0, 2] {
                let before = self.pos;
                self.step_axis(world, axis, step[axis], was_on_ground);
                // Accroupi au sol : on ne descend pas d'un bord (comme dans Minecraft).
                if axis != 1
                    && crouching
                    && was_on_ground
                    && self.vel.y <= 0.0
                    && !self.supported(world)
                {
                    self.pos[axis] = before[axis];
                    self.vel[axis] = 0.0;
                }
            }
        }
        // (v185) En nageant contre un bord, la tête presque hors de l'eau : on s'en hisse,
        // comme dans Minecraft.
        if swims && self.bumped && wish != Vec3::ZERO && self.free_above(world) {
            self.vel.y = self.vel.y.max(LEDGE_BOOST);
        }
        // Mode FPS : en descendant d'une dalle (une marche d'au plus STEP_HEIGHT), on reste
        // collé au sol, sans chute ni atterrissage (sauf si on vient de sauter).
        if fps && was_on_ground && !self.on_ground && !self.flying && self.vel.y <= 0.0 {
            let saved = self.pos;
            if self.move_axis(world, 1, -STEP_HEIGHT) && self.slide.is_none() {
                self.on_ground = true;
                self.vel.y = 0.0;
            } else {
                self.pos = saved;
                self.slide = None;
            }
        }
        // Atterrissage en mode FPS : les jambes encaissent selon la vitesse de chute.
        if fps && self.on_ground && !was_on_ground && fall_speed > 0.0 {
            self.stamina =
                (self.stamina + cs::STAMINA_LAND_COST * fall_speed / cs::UNIT).min(cs::STAMINA_MAX);
        }
        if let Some(t) = target {
            self.settle_rest(start, t);
        }
    }

    /// (v254) Après un pas parti de `start` vers `target` (exact, f64) : sur chaque axe où le
    /// joueur a fait tout le pas, ce qui manque à la position pour y être est gardé ; là où un
    /// mur, le sol, une marche ou un bord l'a arrêté (vitesse coupée, ou position loin de la
    /// visée), rien.
    fn settle_rest(&mut self, start: Vec3, target: glam::DVec3) {
        for k in 0..3 {
            let left = target[k] - f64::from(self.pos[k]);
            // Quelques unités du dernier chiffre de la position ici, au plus.
            let ulp = f64::from(self.pos[k].abs().max(start[k].abs()).max(1.0) * f32::EPSILON);
            self.rest[k] = if self.vel[k] != 0.0 && left.abs() <= 4.0 * ulp {
                left
            } else {
                0.0
            };
        }
    }

    /// Nage (hors mode FPS) dans le fluide `b` : vitesse voulue plafonnée selon le fluide,
    /// plus le courant ; on y coule doucement, Saut fait remonter, Accroupi plonger. Depuis
    /// la vitesse d'avant ce pas (`v0`, `vy0`) : ni l'accélération de la marche ni la
    /// gravité ne comptent dans un fluide. (v185) Au sol dans moins de 0,4 bloc de fluide,
    /// Saut est un vrai saut, comme dans Minecraft.
    fn swim(&mut self, b: &Bath, wish: Vec3, m: &MoveInput, v0: Vec3, vy0: f32, dt: f32) {
        let water = b.fluid == Fluid::Water;
        let (cap, sink, up, current, grip) = if water {
            let cap = if m.sprint {
                SWIM_WATER_SPRINT
            } else {
                SWIM_WATER
            };
            (cap, SINK_WATER, SWIM_UP_WATER, CURRENT_WATER, 4.5)
        } else {
            (SWIM_LAVA, SINK_LAVA, SWIM_UP_LAVA, CURRENT_LAVA, 14.0)
        };
        let k = (dt * grip).min(1.0);
        let target = wish * cap + b.current * current;
        self.vel.x = v0.x + (target.x - v0.x) * k;
        self.vel.z = v0.z + (target.z - v0.z) * k;
        if m.jump && self.on_ground && b.depth <= SHALLOW {
            self.vel.y = JUMP_SPEED;
            return;
        }
        let up = if m.jump {
            up
        } else if m.sneak && water {
            DIVE_WATER
        } else {
            sink
        };
        // On garde l'élan d'un saut hors de l'eau quelques instants, mais une chute est
        // freinée aussitôt.
        let k = (dt * if vy0 < up { 8.0 } else { 3.0 }).min(1.0);
        self.vel.y = vy0 + (up - vy0) * k;
    }

    /// (v185) La boîte du joueur montée de 0,6 bloc ne touche ni bloc ni fluide : en nageant
    /// contre un bord, on peut s'en hisser (voir `LEDGE_BOOST`).
    fn free_above(&self, world: &World) -> bool {
        let h = Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH);
        let lift = Vec3::Y * 0.6;
        let (pmin, pmax) = (
            self.pos - h + lift,
            self.pos + h + lift + Vec3::Y * self.height(),
        );
        let lo = pmin.floor().as_ivec3();
        let hi = (pmax - Vec3::splat(TOUCH)).floor().as_ivec3();
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    if crate::fluids::surface(world, [x, y, z])
                        .is_some_and(|(_, s)| y as f32 + s > pmin.y)
                    {
                        return false;
                    }
                    for (bmin, bmax) in collision_boxes(world, x, y, z) {
                        if (0..3).all(|k| pmin[k] < bmax[k] - TOUCH && pmax[k] > bmin[k] + TOUCH) {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Vitesse horizontale (blocs/s).
    pub fn ground_speed(&self) -> f32 {
        Vec3::new(self.vel.x, 0.0, self.vel.z).length()
    }

    /// Une image de déplacement façon Counter-Strike : saut (nouvel appui exigé),
    /// friction au sol sauf l'image du saut (bunny hop), accélération au sol, contrôle
    /// en l'air avec la vitesse voulue plafonnée (air strafe), fatigue des jambes.
    fn cs_move(&mut self, m: &MoveInput, wish: Vec3, dt: f32) {
        // Fatigue : récupération ; accroupis répétés.
        self.stamina = (self.stamina - cs::STAMINA_RECOVERY * dt).max(0.0);
        if m.sneak && !self.sneak_was_held {
            self.duck_speed = (self.duck_speed - cs::DUCK_SPEED_COST).max(cs::DUCK_SPEED_MIN);
        }
        self.sneak_was_held = m.sneak;
        self.duck_speed = (self.duck_speed + cs::DUCK_SPEED_RECOVERY * dt).min(cs::DUCK_SPEED_MAX);
        // Un appui sur saut reste valable un tick de CS (1/64 s) : sauter à l'atterrissage.
        if m.jump_pressed {
            self.jump_buffer = cs::TICK;
        } else {
            self.jump_buffer = (self.jump_buffer - dt).max(0.0);
        }

        // Accroupi : vitesse d'accroupi tout de suite (dès l'appui, sans attendre que
        // le corps soit descendu).
        // Arme en main : même rapport que dans CS (vitesse de l'arme / 250).
        let carry = if self.carry == 0 {
            250.0
        } else {
            self.carry as f32
        } / 250.0;
        let max_speed = carry
            * if m.sneak {
                FPS_SPRINT * cs::DUCK_MULT
            } else if m.sprint {
                FPS_SPRINT
            } else {
                FPS_WALK
            };
        let wish_len = wish.length();
        let wish_dir = if wish_len > 1e-4 {
            wish / wish_len
        } else {
            Vec3::ZERO
        };
        let wish_speed = max_speed * wish_len.min(1.0);
        let rested = 1.0 - self.stamina / 100.0;

        if self.on_ground {
            if self.jump_buffer > 0.0 {
                // Saut : pas de friction à cette image (c'est ce qui permet le bunny hop).
                self.jump_buffer = 0.0;
                self.vel.y = cs::JUMP_IMPULSE * rested;
                self.stamina = (self.stamina + cs::STAMINA_JUMP_COST * cs::JUMP_IMPULSE / cs::UNIT)
                    .min(cs::STAMINA_MAX);
                self.on_ground = false;
                self.accelerate(
                    wish_dir,
                    wish_speed,
                    cs::AIR_ACCELERATE,
                    Some(cs::AIR_WISH_CAP),
                    dt,
                );
            } else {
                self.friction(dt);
                // Aucune touche de direction : on s'arrête net (la friction de CS seule
                // laissait glisser un tiers de seconde après avoir lâché la touche).
                if wish_len <= 1e-4 {
                    let speed = self.ground_speed();
                    let k = (speed - FPS_IDLE_BRAKE * dt).max(0.0) / speed.max(1e-6);
                    self.vel.x *= k;
                    self.vel.z *= k;
                }
                // Accroupi au sol : ralenti net à la vitesse d'accroupi.
                let speed = self.ground_speed();
                if m.sneak && speed > max_speed {
                    let k = max_speed / speed;
                    self.vel.x *= k;
                    self.vel.z *= k;
                }
                // Jambes fatiguées : ralenti au sol, tick après tick.
                if self.stamina > 0.0 {
                    let k = rested.powf(dt / cs::TICK);
                    self.vel.x *= k;
                    self.vel.z *= k;
                }
                self.accelerate(wish_dir, wish_speed * rested, cs::ACCELERATE, None, dt);
            }
        } else {
            self.accelerate(
                wish_dir,
                wish_speed,
                cs::AIR_ACCELERATE,
                Some(cs::AIR_WISH_CAP),
                dt,
            );
        }
        self.vel.y = (self.vel.y - cs::GRAVITY * dt).max(-3500.0 * cs::UNIT);
    }

    /// Friction au sol : au moins `sv_stopspeed` est retiré, pour s'arrêter net.
    fn friction(&mut self, dt: f32) {
        let speed = self.ground_speed();
        if speed < 0.1 * cs::UNIT {
            self.vel.x = 0.0;
            self.vel.z = 0.0;
            return;
        }
        let drop = speed.max(cs::STOP_SPEED) * cs::FRICTION * dt;
        let k = (speed - drop).max(0.0) / speed;
        self.vel.x *= k;
        self.vel.z *= k;
    }

    /// Accélération vers `dir` : seul ce qui manque pour atteindre la vitesse voulue
    /// (plafonnée à `cap` en l'air) dans cette direction est ajouté.
    fn accelerate(&mut self, dir: Vec3, wish_speed: f32, accel: f32, cap: Option<f32>, dt: f32) {
        if wish_speed <= 0.0 {
            return;
        }
        let target = cap.map_or(wish_speed, |c| wish_speed.min(c));
        let current = self.vel.x * dir.x + self.vel.z * dir.z;
        let add = target - current;
        if add <= 0.0 {
            return;
        }
        let gain = (accel * wish_speed * dt).min(add);
        self.vel.x += gain * dir.x;
        self.vel.z += gain * dir.z;
    }

    /// Déplacement sur un axe, avec atterrissage et montée automatique des marches.
    fn step_axis(&mut self, world: &World, axis: usize, d: f32, was_on_ground: bool) {
        let before = self.pos;
        if !self.move_axis(world, axis, d) {
            return;
        }
        if axis == 1 {
            if d < 0.0 {
                match self.slide.take() {
                    // Tête d'un joueur déjà perché : on n'y tient pas, on glisse du côté
                    // le plus proche du bord.
                    Some(c) => {
                        let off = self.pos - c;
                        let ax = if off.x.abs() >= off.z.abs() { 0 } else { 2 };
                        self.vel[ax] = if off[ax] < 0.0 { -SLIDE } else { SLIDE };
                    }
                    None => self.on_ground = true,
                }
            }
            self.vel.y = 0.0;
            return;
        }
        // Marche automatique : on remonte d'au plus STEP_HEIGHT (dalles, escaliers).
        if (was_on_ground || self.on_ground) && !self.flying {
            let blocked = self.pos;
            self.pos = before;
            // On monte autant que le plafond le permet (une marche basse passe sous un
            // plafond bas : il suffit qu'on tienne debout dessus).
            self.move_axis(world, 1, STEP_HEIGHT);
            let raised = self.pos.y - before.y;
            if raised > 1e-4 {
                self.move_axis(world, axis, d);
                if (self.pos[axis] - before[axis]).abs()
                    > (blocked[axis] - before[axis]).abs() + 1e-4
                {
                    self.move_axis(world, 1, -raised);
                    self.on_ground = true;
                    return;
                }
            }
            self.pos = blocked;
        }
        self.vel[axis] = 0.0;
        self.bumped = true;
    }

    /// Y a-t-il un appui sous les pieds (à moins de 0,6 bloc) ?
    fn supported(&mut self, world: &World) -> bool {
        self.support_within(world, 0.6)
    }

    /// Obstacle droit devant (là où le joueur regarde, à l'horizontale), à moins de
    /// `look` blocs : sa distance. Pour le journal des arrêts.
    pub fn obstacle_ahead(&self, world: &World, look: f32) -> Option<f32> {
        let (sy, cy) = self.yaw.sin_cos();
        let (axis, positive) = if sy.abs() > cy.abs() {
            (0, sy > 0.0)
        } else {
            (2, cy < 0.0)
        };
        let from = if self.flying { 0.0 } else { WALL_FROM };
        let d = self.free_ahead(world, axis, positive, look, from);
        (d < look).then_some(d)
    }

    /// Distance libre devant le joueur sur un axe (dans le sens positif ou non), jusqu'à
    /// `look` blocs : jusqu'au premier bloc solide que sa boîte rencontrerait. La boîte
    /// est prise à partir de `from` au-dessus des pieds.
    fn free_ahead(&self, world: &World, axis: usize, positive: bool, look: f32, from: f32) -> f32 {
        let (mut min, max) = self.bounds();
        min.y += from;
        let face = if positive { max[axis] } else { min[axis] };
        // Volume balayé par la face avant.
        let (mut smin, mut smax) = (min, max);
        if positive {
            smin[axis] = face;
            smax[axis] = face + look;
        } else {
            smax[axis] = face;
            smin[axis] = face - look;
        }
        let mut lo = (smin - Vec3::splat(TOUCH)).floor().as_ivec3();
        let hi = (smax - Vec3::splat(TOUCH)).floor().as_ivec3();
        // Une case plus bas : certaines formes dépassent leur case (clôture : 1,5 bloc).
        lo.y -= 1;
        let mut free = look;
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    for (bmin, bmax) in collision_boxes(world, x, y, z) {
                        let side = (0..3).all(|k| {
                            k == axis || (min[k] < bmax[k] - TOUCH && max[k] > bmin[k] + TOUCH)
                        });
                        if !side {
                            continue;
                        }
                        let d = if positive {
                            bmin[axis] - face
                        } else {
                            face - bmax[axis]
                        };
                        // (Un bloc déjà dépassé, ou dans lequel on est, n'est pas devant.)
                        if d >= -TOUCH && d < free {
                            free = d.max(0.0);
                        }
                    }
                }
            }
        }
        free
    }

    /// Sol à moins de `d` sous les pieds.
    fn support_within(&mut self, world: &World, d: f32) -> bool {
        let saved = self.pos;
        let hit = self.move_axis(world, 1, -d);
        self.pos = saved;
        self.slide = None;
        hit
    }

    /// Déplace le joueur sur un axe et le replace contre le premier bloc solide rencontré.
    ///
    /// Collision « balayée » : un bloc n'arrête le joueur que s'il était devant lui avant le
    /// déplacement et qu'il serait traversé après. Le joueur se pose alors **exactement**
    /// contre lui (pieds pile à la hauteur du sol, sans marge) : au repos, la gravité le
    /// ramène chaque image sur la même hauteur et le contact est détecté à chaque image
    /// (plus de Y qui oscille entre ,000 et ,001, ni d'images « en l'air » sur une dalle).
    fn move_axis(&mut self, world: &World, axis: usize, d: f32) -> bool {
        if d == 0.0 {
            return false;
        }
        let (bmin0, bmax0) = self.bounds();
        self.pos[axis] += d;
        let (min, max) = self.bounds();
        // Cases couvertes par le trajet (avant et après) sur cet axe.
        let lo = min.min(bmin0).floor().as_ivec3();
        let hi = (max.max(bmax0) - Vec3::splat(TOUCH)).floor().as_ivec3();
        let (below, above) = if axis == 1 {
            (0.0, self.height())
        } else {
            (HALF_WIDTH, HALF_WIDTH)
        };
        let mut hit = false;
        // Les autres joueurs : mêmes règles que les blocs (on ne s'arrête que contre un
        // joueur qui était devant ; deux joueurs déjà l'un dans l'autre peuvent se séparer).
        self.slide = None;
        let mut on_player: Option<(f32, Other)> = None;
        for i in 0..self.others.len() {
            let o = self.others[i];
            let h = Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH);
            let (bmin, bmax) = (o.feet - h, o.feet + h + Vec3::Y * HEIGHT);
            let (pmin, pmax) = self.bounds();
            let side = (0..3)
                .all(|k| k == axis || (pmin[k] < bmax[k] - TOUCH && pmax[k] > bmin[k] + TOUCH));
            // (v500) Seulement le dessus de leur tête, en descendant (`heads_only`).
            if !side || (self.heads_only && (axis != 1 || d > 0.0)) {
                continue;
            }
            if d > 0.0 {
                if bmin[axis] >= bmax0[axis] - TOUCH && pmax[axis] > bmin[axis] {
                    self.pos[axis] = self.pos[axis].min(bmin[axis] - above);
                    hit = true;
                }
            } else if bmax[axis] <= bmin0[axis] + TOUCH && pmin[axis] < bmax[axis] {
                self.pos[axis] = self.pos[axis].max(bmax[axis] + below);
                hit = true;
                if axis == 1 && on_player.is_none_or(|(top, _)| bmax.y > top) {
                    on_player = Some((bmax.y, o));
                }
            }
        }
        // Boîtes solides (écrans vidéo ; (v500) corps des Évidés) : mêmes règles que les blocs.
        for i in 0..self.solids.len() + self.mobs.len() {
            let (bmin, bmax) = match self.solids.get(i) {
                Some(b) => *b,
                None => self.mobs[i - self.solids.len()],
            };
            let (pmin, pmax) = self.bounds();
            let side = (0..3)
                .all(|k| k == axis || (pmin[k] < bmax[k] - TOUCH && pmax[k] > bmin[k] + TOUCH));
            if !side {
                continue;
            }
            if d > 0.0 {
                if bmin[axis] >= bmax0[axis] - TOUCH && pmax[axis] > bmin[axis] {
                    self.pos[axis] = self.pos[axis].min(bmin[axis] - above);
                    hit = true;
                }
            } else if bmax[axis] <= bmin0[axis] + TOUCH && pmin[axis] < bmax[axis] {
                self.pos[axis] = self.pos[axis].max(bmax[axis] + below);
                hit = true;
            }
        }
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    for (bmin, bmax) in collision_boxes(world, x, y, z) {
                        let (pmin, pmax) = self.bounds();
                        // Recouvrement sur les deux autres axes (un contact pile ne compte pas :
                        // on glisse le long d'un mur ou sur le sol sans s'y accrocher).
                        let side = (0..3).all(|k| {
                            k == axis || (pmin[k] < bmax[k] - TOUCH && pmax[k] > bmin[k] + TOUCH)
                        });
                        if !side {
                            continue;
                        }
                        if d > 0.0 {
                            // Bloc devant (au-dessus / plus loin) avant le pas, et atteint.
                            if bmin[axis] >= bmax0[axis] - TOUCH && pmax[axis] > bmin[axis] {
                                self.pos[axis] = self.pos[axis].min(bmin[axis] - above);
                                hit = true;
                            }
                        } else if bmax[axis] <= bmin0[axis] + TOUCH && pmin[axis] < bmax[axis] {
                            self.pos[axis] = self.pos[axis].max(bmax[axis] + below);
                            hit = true;
                        }
                    }
                }
            }
        }
        // Posé sur la tête d'un joueur (et pas sur un bloc plus haut) qui est lui-même perché.
        if let Some((top, o)) = on_player {
            if o.stacked && (self.pos.y - top).abs() < TOUCH {
                self.slide = Some(o.feet);
            }
        }
        hit
    }
}

/// (v269) Les allures du joueur, pour ce qui se déplace comme lui (L'Évidé) : marche, course,
/// marche accroupie (blocs par seconde), pesanteur et élan du saut.
pub(crate) const GAIT: [f32; 5] = [WALK, SPRINT, SNEAK, GRAVITY, JUMP_SPEED];
/// (v272) Et sa nage dans l'eau : lente, rapide, vers le haut (blocs par seconde).
pub(crate) const SWIM: [f32; 3] = [SWIM_WATER, SWIM_WATER_SPRINT, SWIM_UP_WATER];

/// Boîtes de collision (coordonnées monde) du bloc en (x, y, z) : la forme réelle
/// (dalle, escalier, clôture reliée à ses voisins…), pas un cube entier.
pub(crate) fn collision_boxes(world: &World, x: i32, y: i32, z: i32) -> Vec<(Vec3, Vec3)> {
    let def = world.get(x, y, z).def();
    if !def.solid {
        return Vec::new();
    }
    let o = Vec3::new(x as f32, y as f32, z as f32);
    // (v283) Neige fine : on s'y enfonce d'une couche (une seule couche ne retient rien, elle
    // n'est d'ailleurs pas solide ; huit couches arrêtent à 14 seizièmes).
    if let Some(minelib_world::registry::Layers::Snow(h)) =
        minelib_world::registry::Layers::of(world.get(x, y, z))
    {
        let top = 2 * h.saturating_sub(1);
        return if top == 0 {
            Vec::new()
        } else {
            vec![(o, o + Vec3::new(1.0, top as f32 / 16.0, 1.0))]
        };
    }
    // (v251) La forme dessinée (`shape_boxes`) : une vitre seule, en croix, arrête le joueur
    // sur toute sa croix (avant : seulement sur son poteau du milieu, on passait au travers).
    let mut boxes = minelib_world::registry::shape_boxes(world.get(x, y, z), |dx, dy, dz| {
        world.get(x + dx, y + dy, z + dz)
    });
    if let Shape::Post(_) = def.shape {
        // Bras sur toute la hauteur : on ne passe pas entre les barreaux.
        for (a, b) in &mut boxes {
            a[1] = 0;
            b[1] = 16;
        }
    }
    boxes
        .into_iter()
        .map(|(a, b)| {
            (
                o + Vec3::new(a[0] as f32, a[1] as f32, a[2] as f32) / 16.0,
                o + Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32) / 16.0,
            )
        })
        .collect()
}

/// (v209) Un joueur dont les pieds sont en `feet` (accroupi de `crouch`) est sur une
/// échelle ou une liane : pour entendre les échelles des autres joueurs du monde en ligne,
/// dont on ne connaît que la position.
pub fn ladder_at(world: &World, feet: Vec3, crouch: f32) -> bool {
    let mut p = Player::new(feet);
    p.crouch = crouch;
    p.ladder(world, false).is_some()
}

/// Échelle ou liane (`ladder:<côté>`, `vine:<côté>`) : côté du mur où elle est
/// accrochée. Les lianes se grimpent comme des échelles (hors mode FPS).
fn climbable(key: &str, fps: bool) -> Option<&str> {
    key.strip_prefix("ladder:")
        .or_else(|| key.strip_prefix("vine:").filter(|_| !fps))
}

#[cfg(test)]
mod tests {
    use super::*;
    use minelib_world::{BlockId, ChunkPos};

    #[test]
    fn spectator_flies_through_blocks() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.0, 12.0, 8.0));
        p.flying = true;
        p.noclip = true;
        p.pitch = 0.0;
        let down = MoveInput {
            up: -1.0,
            ..Default::default()
        };
        for _ in 0..60 {
            p.update(&w, &down, 1.0 / 30.0);
        }
        assert!(
            p.pos.y < 10.0,
            "doit traverser le sol de pierre : {}",
            p.pos.y
        );
        // Sans le mode spectateur, le sol arrête le joueur.
        let mut q = Player::new(Vec3::new(8.0, 12.0, 8.0));
        q.flying = true;
        for _ in 0..60 {
            q.update(&w, &down, 1.0 / 30.0);
        }
        assert!(q.pos.y >= 11.0 - 1e-3, "{}", q.pos.y);
    }

    fn flat_world() -> World {
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        for z in 0..16 {
            for x in 0..16 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        w
    }

    #[test]
    fn swims_in_water_and_lava_like_minecraft() {
        let mut w = flat_world();
        for y in 11..16 {
            for z in 0..16 {
                for x in 0..16 {
                    w.set(x, y, z, BlockId::WATER);
                }
            }
        }
        let dt = 1.0 / 64.0;
        // On tombe dedans : freiné, puis on coule doucement.
        let mut p = Player::new(Vec3::new(8.5, 15.0, 8.5));
        p.vel.y = -15.0;
        let none = MoveInput::default();
        for _ in 0..32 {
            p.update(&w, &none, dt);
        }
        assert_eq!(p.swimming, Some(Fluid::Water));
        assert!(
            p.vel.y > -1.5 && p.vel.y < 0.0,
            "coule doucement : {}",
            p.vel.y
        );
        // Saut tenu : on remonte.
        let y = p.pos.y;
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        for _ in 0..32 {
            p.update(&w, &jump, dt);
        }
        assert!(p.pos.y > y + 0.5, "remonte : {} → {}", y, p.pos.y);
        // Nage lente à l'horizontale.
        let fwd = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..64 {
            p.update(&w, &fwd, dt);
        }
        let flat = Vec3::new(p.vel.x, 0.0, p.vel.z).length();
        assert!(flat < SWIM_WATER + 0.01, "{flat}");
        // Lave : plus lent encore.
        let lava = minelib_world::registry::registry().by_key("lava").unwrap();
        w.set(8, 11, 8, lava);
        w.set(8, 12, 8, lava);
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        p.update(&w, &none, dt);
        assert_eq!(p.swimming, Some(Fluid::Lava));
    }

    /// (v185) Les vitesses de Minecraft : dans l'eau on coule à 0,5 bloc/s, Saut fait
    /// remonter à 3,5, Accroupi plonger à 4,5, on nage à 2 (3,9 en courant) ; dans la lave,
    /// tout va à 0,8.
    #[test]
    fn sinks_rises_dives_and_swims_at_minecraft_speeds() {
        let mut w = flat_world();
        for y in 11..30 {
            for z in 0..16 {
                for x in 0..16 {
                    w.set(x, y, z, BlockId::WATER);
                }
            }
        }
        let dt = 1.0 / 64.0;
        let run = |p: &mut Player, w: &World, m: MoveInput, s: f32| {
            for _ in 0..(s / dt) as usize {
                p.update(w, &m, dt);
            }
        };
        let flat = |p: &Player| Vec3::new(p.vel.x, 0.0, p.vel.z).length();
        let mut p = Player::new(Vec3::new(2.5, 20.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2;
        run(&mut p, &w, MoveInput::default(), 2.0);
        assert!((p.vel.y + 0.5).abs() < 0.05, "coule : {}", p.vel.y);
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        run(&mut p, &w, jump, 1.5);
        assert!((p.vel.y - 3.5).abs() < 0.1, "remonte : {}", p.vel.y);
        let sneak = MoveInput {
            sneak: true,
            ..Default::default()
        };
        run(&mut p, &w, sneak, 1.5);
        assert!((p.vel.y + 4.5).abs() < 0.1, "plonge : {}", p.vel.y);
        let fwd = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        run(&mut p, &w, fwd, 1.5);
        assert!((flat(&p) - 2.0).abs() < 0.05, "nage : {}", flat(&p));
        let sprint = MoveInput {
            forward: 1.0,
            sprint: true,
            ..Default::default()
        };
        run(&mut p, &w, sprint, 1.5);
        assert!((flat(&p) - 3.9).abs() < 0.1, "nage rapide : {}", flat(&p));
        // Lave.
        let lava = minelib_world::registry::registry().by_key("lava").unwrap();
        let mut w = flat_world();
        for y in 11..25 {
            for z in 0..16 {
                for x in 0..16 {
                    w.set(x, y, z, lava);
                }
            }
        }
        let mut p = Player::new(Vec3::new(8.5, 18.0, 8.5));
        run(&mut p, &w, MoveInput::default(), 1.0);
        assert!(
            (p.vel.y + 0.8).abs() < 0.05,
            "coule dans la lave : {}",
            p.vel.y
        );
        run(&mut p, &w, jump, 1.0);
        assert!(
            (p.vel.y - 0.8).abs() < 0.05,
            "remonte de la lave : {}",
            p.vel.y
        );
    }

    /// (v185) Le courant pousse : immobile dans un ruisseau, on descend avec lui (jusqu'à
    /// 1,4 bloc/s, comme dans Minecraft) ; dans un lac (que des sources), rien.
    #[test]
    fn the_current_carries_the_player_downstream() {
        let reg = minelib_world::registry::registry();
        let mut w = flat_world();
        for x in 0..16 {
            w.set(x, 11, 7, BlockId::STONE);
            w.set(x, 11, 9, BlockId::STONE);
        }
        w.set(2, 11, 8, BlockId::WATER);
        for (i, x) in (3..10).enumerate() {
            let flow = reg.by_key(&format!("water_flow:{}", 7 - i)).unwrap();
            w.set(x, 11, 8, flow);
        }
        let dt = 1.0 / 64.0;
        let mut p = Player::new(Vec3::new(3.5, 11.0, 8.5));
        for _ in 0..64 {
            p.update(&w, &MoveInput::default(), dt);
        }
        assert!(p.pos.x > 4.3, "emporté : {}", p.pos.x);
        assert!(p.vel.x > 0.8 && p.vel.x < 1.45, "{}", p.vel.x);
        assert!(p.vel.z.abs() < 0.01);
        // Lac : immobile.
        let mut w = flat_world();
        for z in 0..16 {
            for x in 0..16 {
                w.set(x, 11, z, BlockId::WATER);
            }
        }
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        for _ in 0..64 {
            p.update(&w, &MoveInput::default(), dt);
        }
        assert!(Vec3::new(p.vel.x, 0.0, p.vel.z).length() < 1e-4);
    }

    /// (v185) Sortir de l'eau comme dans Minecraft : on se hisse sur le bord en nageant
    /// contre lui (Saut tenu), et dans une flaque (moins de 0,4 bloc) Saut est un vrai saut.
    #[test]
    fn climbs_out_of_a_pool_and_jumps_out_of_a_puddle() {
        let mut w = flat_world();
        // Bassin de deux blocs de fond (x < 10) ; au-delà, le bord (dessus à y = 13).
        for z in 0..16 {
            for x in 0..16 {
                let b = if x < 10 {
                    BlockId::WATER
                } else {
                    BlockId::STONE
                };
                w.set(x, 11, z, b);
                w.set(x, 12, z, b);
            }
        }
        let dt = 1.0 / 64.0;
        let mut p = Player::new(Vec3::new(6.5, 11.2, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2;
        let out = MoveInput {
            forward: 1.0,
            jump: true,
            ..Default::default()
        };
        let mut t = 0.0;
        while p.pos.x < 11.0 && t < 4.0 {
            p.update(&w, &out, dt);
            t += dt;
        }
        assert!(
            p.pos.x >= 11.0 && p.pos.y > 13.0 - 1e-3,
            "{:?} après {t} s",
            p.pos
        );
        // Flaque : niveau 2 (2/9 de bloc) sur le sol.
        let puddle = minelib_world::registry::registry()
            .by_key("water_flow:2")
            .unwrap();
        let mut w = flat_world();
        for z in 0..16 {
            for x in 0..16 {
                w.set(x, 11, z, puddle);
            }
        }
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        p.update(&w, &MoveInput::default(), dt);
        assert!(p.on_ground && p.swimming == Some(Fluid::Water));
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        let mut top: f32 = 0.0;
        for _ in 0..40 {
            p.update(&w, &jump, dt);
            top = top.max(p.pos.y);
        }
        assert!(top > 12.1, "saut hors de la flaque : {top}");
    }

    #[test]
    fn in_fps_mode_water_stops_falls_but_neither_slows_nor_lets_swim() {
        let mut w = flat_world();
        for y in 11..15 {
            for z in 0..16 {
                for x in 0..16 {
                    w.set(x, y, z, BlockId::WATER);
                }
            }
        }
        let dt = 1.0 / 64.0;
        let fps = |forward: f32, jump: bool| MoveInput {
            forward,
            jump,
            jump_pressed: jump,
            sprint: true,
            fps: true,
            ..Default::default()
        };
        // On tombe dedans : la chute est arrêtée.
        let mut p = Player::new(Vec3::new(8.5, 16.0, 8.5));
        p.vel.y = -15.0;
        for _ in 0..24 {
            p.update(&w, &fps(0.0, false), dt);
        }
        assert_eq!(p.swimming, Some(Fluid::Water));
        assert!(p.vel.y > -4.0, "chute arrêtée : {}", p.vel.y);
        // Saut tenu en pleine eau : on ne nage pas, on ne remonte pas.
        let y = p.pos.y;
        for _ in 0..32 {
            p.update(&w, &fps(0.0, true), dt);
        }
        assert!(p.pos.y < y, "pas de nage : {} → {}", y, p.pos.y);
        // Au fond, on court aussi vite qu'ailleurs.
        for _ in 0..400 {
            p.update(&w, &fps(0.0, false), dt);
        }
        assert!(p.on_ground);
        for _ in 0..128 {
            p.update(&w, &fps(1.0, false), dt);
        }
        let flat = Vec3::new(p.vel.x, 0.0, p.vel.z).length();
        assert!(flat > FPS_SPRINT * 0.95, "pas ralenti : {flat}");
    }

    #[test]
    fn falls_and_lands_on_ground() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 15.0, 8.5));
        for _ in 0..200 {
            p.update(&w, &MoveInput::default(), 1.0 / 60.0);
        }
        assert!(p.on_ground);
        assert!((p.pos.y - 11.0).abs() < 0.01, "y = {}", p.pos.y);
    }

    /// (v254) Loin du centre du monde (300 000 blocs, où un f32 ne vaut qu'à 3 cm près), à
    /// 300 images par seconde, on vole aussi loin qu'au centre : le reste de chaque petit pas
    /// est gardé pour le suivant (sans lui, chaque pas de 4 cm s'arrondissait à 3 cm).
    #[test]
    fn far_from_the_origin_small_steps_keep_their_speed() {
        let w = World::new(0);
        let m = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        let flown = |x0: f32| {
            let mut p = Player::new(Vec3::new(x0, 100.0, 0.5));
            p.flying = true;
            p.pitch = 0.0;
            p.yaw = std::f32::consts::FRAC_PI_2; // vers +X
            for _ in 0..300 {
                p.update(&w, &m, 1.0 / 300.0);
            }
            f64::from(p.pos.x) - f64::from(x0)
        };
        let near = flown(0.3);
        let far = flown(300_000.3);
        assert!(near > 5.0, "{near}");
        assert!((far - near).abs() < 0.07, "au centre {near}, loin {far}");
    }

    /// (v258) En mode FPS, les pas ne dépendent que de l'état envoyé (`net_state`) : un joueur
    /// refait depuis cet état (l'hôte, un invité qui se corrige, le vérificateur qui rejoue les
    /// coups) fait exactement les mêmes pas, au dernier chiffre près (le reste de la v254
    /// les faisait différer : fausses preuves contre l'hôte). Hors mode FPS, le reste est gardé.
    #[test]
    fn fps_steps_depend_only_on_the_sent_state() {
        let w = flat_world();
        let run = |fps: bool| {
            let mut a = Player::new(Vec3::new(3.3, 11.0, 4.7));
            a.yaw = 0.61;
            let walk = |k: usize| MoveInput {
                forward: if k % 97 < 70 { 1.0 } else { -0.4 },
                strafe: if k % 53 < 20 { 0.8 } else { 0.0 },
                jump: k.is_multiple_of(131),
                jump_pressed: k.is_multiple_of(131),
                fps,
                ..Default::default()
            };
            for k in 0..300 {
                a.update(&w, &walk(k), crate::session::SIM_TICK);
            }
            let mut b = Player::new(a.pos);
            b.set_net_state(&a.net_state());
            b.yaw = a.yaw;
            b.pitch = a.pitch;
            let mut same = true;
            for k in 300..900 {
                a.update(&w, &walk(k), crate::session::SIM_TICK);
                b.update(&w, &walk(k), crate::session::SIM_TICK);
                same &= a.pos == b.pos;
            }
            (same, a.rest != glam::DVec3::ZERO)
        };
        assert_eq!(run(true), (true, false), "mode FPS : les mêmes pas, sans reste");
        assert!(run(false).1, "hors mode FPS, le reste est gardé");
    }

    #[test]
    fn wall_blocks_movement() {
        let mut w = flat_world();
        w.set(10, 11, 8, BlockId::STONE);
        w.set(10, 12, 8, BlockId::STONE);
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2; // regarde vers +X
        let m = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..120 {
            p.update(&w, &m, 1.0 / 60.0);
        }
        assert!(p.pos.x <= 10.0 - HALF_WIDTH + 0.01, "x = {}", p.pos.x);
        assert!(p.pos.x > 9.5);
    }

    /// (v251) Une vitre seule est dessinée en croix : elle arrête le joueur sur toute sa croix
    /// (avant, seulement sur son poteau du milieu : on passait dans ses bras).
    #[test]
    fn a_lone_pane_stops_the_player_on_its_whole_cross() {
        let pane = minelib_world::registry::registry().by_key("pane").unwrap();
        let mut w = flat_world();
        w.set(10, 11, 8, pane);
        // À z = 8 : la boîte du joueur (z de 7,7 à 8,3) passe à côté du poteau (8,44 à 8,56),
        // pas à côté du bras nord (x de 10,44 à 10,56, z de 8 à 8,44).
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.0));
        p.yaw = std::f32::consts::FRAC_PI_2; // vers +X
        let m = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..120 {
            p.update(&w, &m, 1.0 / 60.0);
        }
        assert!(p.pos.x <= 10.4375 - HALF_WIDTH + 1e-3, "x = {}", p.pos.x);
        assert!(p.pos.x > 10.0, "x = {}", p.pos.x);
    }

    #[test]
    fn walks_up_slabs_but_not_full_blocks() {
        let reg = minelib_world::registry::registry();
        let slab = reg.by_key("slab:stone:bottom").unwrap();
        let mut w = flat_world();
        w.set(10, 11, 8, slab);
        w.set(10, 11, 9, slab);
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.6));
        p.yaw = std::f32::consts::FRAC_PI_2; // vers +X
        let m = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..90 {
            p.update(&w, &m, 1.0 / 60.0);
        }
        assert!(
            p.pos.x > 10.5,
            "la dalle doit se franchir : x = {}",
            p.pos.x
        );
        assert!(
            (p.pos.y - 11.5).abs() < 0.05 || p.pos.x > 11.3,
            "y = {}",
            p.pos.y
        );
        // Une clôture ne se traverse pas (bras sur toute la hauteur entre deux poteaux).
        let fence = reg.by_key("fence_oak").unwrap();
        let mut w = flat_world();
        for z in 0..16 {
            w.set(10, 11, z, fence);
        }
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2;
        for _ in 0..90 {
            p.update(&w, &m, 1.0 / 60.0);
        }
        assert!(p.pos.x < 10.4, "x = {}", p.pos.x);
    }

    #[test]
    fn standing_height_is_exact_and_stable() {
        // À l'arrêt, à n'importe quel FPS : pieds pile sur le sol, au sol à chaque image.
        let reg = minelib_world::registry::registry();
        let slab = reg.by_key("slab:stone:bottom").unwrap();
        let mut w = flat_world();
        w.set(8, 11, 8, slab);
        for (start, ground) in [
            (Vec3::new(4.5, 12.0, 4.5), 11.0),
            (Vec3::new(8.5, 12.0, 8.5), 11.5),
        ] {
            for dt in [1.0 / 30.0, 1.0 / 144.0, 1.0 / 1000.0, 1.0 / 3000.0] {
                let mut p = Player::new(start);
                for _ in 0..(3.0 / dt) as usize {
                    p.update(&w, &MoveInput::default(), dt);
                }
                for i in 0..500 {
                    p.update(&w, &MoveInput::default(), dt);
                    assert_eq!(p.pos.y, ground, "dt = {dt}, image {i}");
                    assert!(p.on_ground, "dt = {dt}, image {i}");
                }
            }
        }
    }

    #[test]
    fn fps_steps_down_half_blocks_without_falling() {
        // Mode FPS : en descendant une dalle, les pieds suivent le sol aussitôt (pas une
        // image en l'air) ; d'un bloc entier, on tombe.
        let reg = minelib_world::registry::registry();
        let slab = reg.by_key("slab:stone:bottom").unwrap();
        let mut w = flat_world();
        for z in 0..16 {
            w.set(8, 11, z, slab);
            w.set(9, 11, z, slab);
        }
        let mut p = Player::new(Vec3::new(8.5, 11.5, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2; // vers +X
        let m = MoveInput {
            forward: 1.0,
            sprint: true,
            fps: true,
            ..Default::default()
        };
        let dt = 1.0 / 128.0;
        for _ in 0..30 {
            p.update(
                &w,
                &MoveInput {
                    fps: true,
                    ..Default::default()
                },
                dt,
            );
        }
        assert!(p.on_ground && p.pos.y == 11.5);
        let mut stepped = false;
        for _ in 0..200 {
            p.update(&w, &m, dt);
            assert!(p.on_ground, "en l'air en x = {} (y = {})", p.pos.x, p.pos.y);
            if p.pos.x > 10.5 {
                stepped = true;
                break;
            }
        }
        assert!(stepped);
        assert_eq!(p.pos.y, 11.0, "descendu de la dalle");
    }

    #[test]
    fn steps_onto_a_low_step_under_a_low_ceiling() {
        // Plafond à 2 blocs du sol, marche basse et solide (≤ 3/16) à droite : il reste
        // assez de place pour un joueur de 1,8 : on y passe en marchant, sans sauter.
        let reg = minelib_world::registry::registry();
        let (low, top) = reg
            .defs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.solid && !d.full)
            .filter_map(|(i, d)| {
                let b = d.boxes();
                let full = b
                    .iter()
                    .any(|(a, c)| a[0] == 0 && a[2] == 0 && c[0] == 16 && c[2] == 16);
                let h = b.iter().map(|(_, c)| c[1]).max()?;
                (full && b.iter().all(|(a, _)| a[1] == 0) && (1..=3).contains(&h))
                    .then_some((BlockId(i as u16), h as f32 / 16.0))
            })
            .next()
            .expect("une marche basse et solide");
        let mut w = flat_world();
        for z in 0..16 {
            for x in 0..16 {
                w.set(x, 13, z, BlockId::STONE);
            }
            for x in 10..16 {
                w.set(x, 11, z, low);
            }
        }
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2; // vers +X
        let m = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        let dt = 1.0 / 144.0;
        for _ in 0..(2.0 / dt) as usize {
            p.update(&w, &m, dt);
            if p.pos.x > 12.0 {
                break;
            }
        }
        assert!(
            p.pos.x > 12.0,
            "bloqué en x = {} (y = {})",
            p.pos.x,
            p.pos.y
        );
        assert!((p.pos.y - (11.0 + top)).abs() < 1e-3, "y = {}", p.pos.y);
    }

    #[test]
    fn climbs_and_descends_ladders_like_cs() {
        let reg = minelib_world::registry::registry();
        let ladder = reg.by_key("ladder:0").unwrap();
        let mut w = flat_world();
        for y in 11..18 {
            for z in 0..16 {
                w.set(10, y, z, BlockId::STONE); // le mur
            }
            w.set(9, y, 8, ladder);
        }
        for fps in [false, true] {
            // Dans la moitié de la case côté mur, sans toucher la planche : on ne tombe pas,
            // et en tombant on s'y rattrape net.
            let mut p = Player::new(Vec3::new(9.25, 15.0, 8.5));
            p.vel.y = -12.0;
            let none = MoveInput {
                fps,
                ..Default::default()
            };
            p.update(&w, &none, 1.0 / 64.0);
            assert!(
                p.on_ladder && p.vel.y == 0.0,
                "rattrapé net (fps {fps}) : {}",
                p.vel.y
            );
            let y = p.pos.y;
            for _ in 0..64 {
                p.update(&w, &none, 1.0 / 64.0);
            }
            assert!((p.pos.y - y).abs() < 1e-3, "tenu sans toucher (fps {fps})");
            let mut p = Player::new(Vec3::new(9.4, 11.0, 8.5));
            p.yaw = std::f32::consts::FRAC_PI_2; // vers +X (le mur)
            let dt = 1.0 / 64.0;
            let still = MoveInput {
                fps,
                ..Default::default()
            };
            // Hors de la moitié de la case côté mur : pas accroché.
            let mut far = Player::new(Vec3::new(9.1, 11.0, 8.5));
            far.update(&w, &still, dt);
            assert!(!far.on_ladder, "trop loin (fps {fps})");
            let up = MoveInput {
                forward: 1.0,
                fps,
                ..Default::default()
            };
            // On prend de la vitesse en 0,15 s environ.
            for _ in 0..64 {
                p.update(&w, &up, dt);
                if p.vel.y > 0.0 {
                    break;
                }
            }
            p.update(&w, &up, dt);
            assert!(p.on_ladder, "fps {fps}");
            assert!(
                p.vel.y > 0.0 && p.vel.y < LADDER_NOISY,
                "pas tout de suite à fond : {}",
                p.vel.y
            );
            for _ in 0..26 {
                p.update(&w, &up, dt);
            }
            assert!(p.vel.y >= LADDER_NOISY, "à fond (fps {fps}) : {}", p.vel.y);
            assert!(p.pos.y > 12.2, "monte (fps {fps}) : y = {}", p.pos.y);
            // Rien : on ralentit puis on reste accroché.
            for _ in 0..40 {
                p.update(&w, &still, dt);
            }
            let y = p.pos.y;
            for _ in 0..64 {
                p.update(&w, &still, dt);
            }
            assert!((p.pos.y - y).abs() < 0.01, "accroché (fps {fps})");
            // Accroupi : on monte, mais sous la vitesse qui fait du bruit.
            let sneak = MoveInput {
                forward: 1.0,
                sneak: true,
                fps,
                ..Default::default()
            };
            let mut top = 0.0f32;
            for _ in 0..64 {
                p.update(&w, &sneak, dt);
                top = top.max(p.vel.y);
            }
            assert!(
                top > 0.5 && top < LADDER_NOISY,
                "accroupi (fps {fps}) : {top}"
            );
            // En regardant vers le bas : on descend jusqu'au sol, sans dégâts de chute.
            p.pitch = -1.0;
            for _ in 0..400 {
                p.update(&w, &up, dt);
            }
            assert!(
                (p.pos.y - 11.0).abs() < 1e-3,
                "descend (fps {fps}) : y = {}",
                p.pos.y
            );
            // Dos à l'échelle, on avance : on descend accroché jusqu'au sol, puis on part.
            let mut p = Player::new(Vec3::new(9.4, 15.0, 8.5));
            p.yaw = -std::f32::consts::FRAC_PI_2; // vers −X (dos au mur)
            p.update(&w, &still, dt);
            let mut left_in_air = false;
            for _ in 0..600 {
                p.update(&w, &up, dt);
                if p.pos.y > 11.001 && !p.on_ladder {
                    left_in_air = true;
                }
            }
            assert!(!left_in_air, "décollé de l'échelle en l'air (fps {fps})");
            assert!(
                p.pos.x < 9.0,
                "parti une fois au sol (fps {fps}) : x = {}",
                p.pos.x
            );
            // En haut de l'échelle à pleine vitesse : on arrive sur le mur sans s'envoler.
            let mut p = Player::new(Vec3::new(9.4, 14.0, 8.5));
            p.yaw = std::f32::consts::FRAC_PI_2;
            let mut top = 0.0f32;
            for _ in 0..400 {
                p.update(&w, &up, dt);
                top = top.max(p.pos.y);
            }
            assert!(
                p.pos.x > 10.0 && p.on_ground,
                "sur le mur (fps {fps}) : {:?}",
                p.pos
            );
            assert!(
                top < 18.2,
                "projeté en haut de l'échelle (fps {fps}) : {top}"
            );
            // Au sol contre l'échelle : on s'en éloigne sans effort, à vitesse normale.
            let mut p = Player::new(Vec3::new(9.4, 11.0, 8.5));
            p.yaw = -std::f32::consts::FRAC_PI_2;
            p.update(&w, &still, dt);
            for _ in 0..32 {
                p.update(&w, &up, dt);
            }
            assert!(p.on_ground && p.pos.y < 11.01, "reste au sol (fps {fps})");
            // Comme sans échelle (à 10 cm près).
            let mut q = Player::new(Vec3::new(5.4, 11.0, 4.5));
            q.yaw = -std::f32::consts::FRAC_PI_2;
            q.update(&w, &still, dt);
            for _ in 0..32 {
                q.update(&w, &up, dt);
            }
            assert!(
                (9.4 - p.pos.x) > (5.4 - q.pos.x) - 0.1,
                "s'éloigne (fps {fps}) : {} au lieu de {}",
                9.4 - p.pos.x,
                5.4 - q.pos.x
            );
            // Saut sur l'échelle avec de l'élan : l'élan passe dans la montée.
            let mut p = Player::new(Vec3::new(9.35, 13.0, 8.5));
            p.yaw = std::f32::consts::FRAC_PI_2;
            p.vel = Vec3::new(4.0, 2.0, 0.0);
            p.update(&w, &up, dt);
            assert!(
                p.on_ladder && p.vel.y > 2.5,
                "élan transféré (fps {fps}) : {}",
                p.vel.y
            );
            // Saut depuis l'échelle : projeté en arrière, à la vitesse d'un saut.
            let jump = MoveInput {
                jump_pressed: true,
                fps,
                ..Default::default()
            };
            p.update(&w, &jump, dt);
            assert!(
                !p.on_ladder && p.vel.x < -5.0 && p.vel.y > 0.0 && p.vel.y < -p.vel.x,
                "saut arrière (fps {fps}) : {:?}",
                p.vel
            );
            // Rien ne nous retient : l'échelle ne nous rattrape pas pendant qu'on s'en va.
            let x0 = p.pos.x;
            for _ in 0..10 {
                p.update(&w, &still, dt);
                assert!(!p.on_ladder, "repris par l'échelle (fps {fps})");
            }
            assert!(
                p.pos.x < x0 - 0.5,
                "projeté en arrière (fps {fps}) : {}",
                p.pos.x
            );
            // Immobile sur l'échelle : aucune glissade de côté.
            let mut p = Player::new(Vec3::new(9.4, 14.0, 8.5));
            p.update(&w, &still, dt);
            p.vel.z = 3.0;
            for _ in 0..64 {
                p.update(&w, &still, dt);
            }
            let z = p.pos.z;
            for _ in 0..64 {
                p.update(&w, &still, dt);
            }
            assert!((p.pos.z - z).abs() < 1e-3, "glisse de côté (fps {fps})");
        }
    }

    #[test]
    fn always_steps_up_slabs_at_any_fps() {
        // Une rangée de dalles puis une rangée de blocs pleins posés dessus (escalier de
        // demi-blocs) : montée sans sauter, à 30 comme à 3000 images/s.
        let reg = minelib_world::registry::registry();
        let slab = reg.by_key("slab:stone:bottom").unwrap();
        for dt in [1.0 / 30.0, 1.0 / 144.0, 1.0 / 1000.0, 1.0 / 3000.0] {
            let mut w = flat_world();
            for z in 0..16 {
                w.set(10, 11, z, slab);
                w.set(11, 11, z, BlockId::STONE);
                w.set(12, 11, z, BlockId::STONE);
                w.set(12, 12, z, slab);
            }
            let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
            p.yaw = std::f32::consts::FRAC_PI_2; // vers +X
            let m = MoveInput {
                forward: 1.0,
                ..Default::default()
            };
            for _ in 0..(2.0 / dt) as usize {
                p.update(&w, &m, dt);
                if p.pos.x > 12.6 {
                    break;
                }
            }
            assert!(
                p.pos.x > 12.6,
                "dt = {dt} : bloqué en x = {} (y = {})",
                p.pos.x,
                p.pos.y
            );
            // Encore un peu sur la dernière marche, puis à l'arrêt : pile sur la dalle.
            for _ in 0..(0.5 / dt) as usize {
                p.update(&w, &MoveInput::default(), dt);
            }
            assert_eq!(p.pos.y, 12.5, "dt = {dt}");
        }
    }

    /// (v209) Le retour de la compensation du clavier (`nudge`) ne fait jamais tomber d'un
    /// bord : debout sur un pilier d'un bloc, ramené de deux blocs, il s'arrête au bord.
    #[test]
    fn the_key_lag_nudge_never_walks_off_an_edge() {
        let mut w = flat_world();
        for y in 11..13 {
            w.set(8, y, 8, BlockId::STONE);
        }
        let mut p = Player::new(Vec3::new(8.5, 13.0, 8.5));
        for _ in 0..30 {
            p.update(&w, &MoveInput::default(), 1.0 / 64.0);
        }
        assert!(p.on_ground && (p.pos.y - 13.0).abs() < 1e-3, "{:?}", p.pos);
        p.nudge(&w, Vec3::new(0.0, 0.0, 2.0), 0.0);
        assert!(
            p.pos.z > 8.5 && p.pos.z < 9.0 + HALF_WIDTH + 1e-3,
            "{:?}",
            p.pos
        );
        for _ in 0..30 {
            p.update(&w, &MoveInput::default(), 1.0 / 64.0);
        }
        assert!(
            (p.pos.y - 13.0).abs() < 1e-3,
            "toujours sur le pilier : {:?}",
            p.pos
        );
        // En l'air (tombé d'un bord pendant le retard, `lift`) : remonté puis ramené.
        let mut p = Player::new(Vec3::new(8.5, 12.4, 9.8));
        p.nudge(&w, Vec3::new(0.0, 0.0, -1.3), 0.6);
        assert!((p.pos.z - 8.5).abs() < 1e-3, "{:?}", p.pos);
    }

    #[test]
    fn sneaking_does_not_walk_off_edges() {
        let w = flat_world(); // sol en y = 10 sur x, z dans 0..16
        let mut p = Player::new(Vec3::new(14.5, 11.0, 8.5));
        p.update(&w, &MoveInput::default(), 1.0 / 60.0);
        p.yaw = std::f32::consts::FRAC_PI_2; // vers +X : le bord est en x = 16
        let m = MoveInput {
            forward: 1.0,
            sneak: true,
            ..Default::default()
        };
        for _ in 0..240 {
            p.update(&w, &m, 1.0 / 60.0);
        }
        assert!(
            p.on_ground && (p.pos.y - 11.0).abs() < 0.01,
            "tombé : {:?}",
            p.pos
        );
        assert!(
            p.pos.x > 15.5 && p.pos.x < 16.0 + HALF_WIDTH,
            "x = {}",
            p.pos.x
        );
        assert!(p.eye().y < 11.0 + EYE - 0.25);
        // Sans s'accroupir, on tombe.
        let m = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..120 {
            p.update(&w, &m, 1.0 / 60.0);
        }
        assert!(p.pos.y < 10.5, "y = {}", p.pos.y);
    }

    #[test]
    fn jump_reaches_one_block() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        p.update(&w, &MoveInput::default(), 1.0 / 60.0);
        let mut peak: f32 = 0.0;
        let jump = MoveInput {
            jump: true,
            ..Default::default()
        };
        p.update(&w, &jump, 1.0 / 60.0);
        for _ in 0..60 {
            p.update(&w, &MoveInput::default(), 1.0 / 60.0);
            peak = peak.max(p.pos.y - 11.0);
        }
        assert!(peak > 1.05 && peak < 1.6, "hauteur de saut = {peak}");
    }

    const TICK: f32 = crate::session::SIM_TICK;

    /// `n` pas de 1/128 s, convertis en pas du jeu (la durée reste la même).
    fn ticks(n: usize) -> usize {
        (n as f32 / 128.0 / TICK).round() as usize
    }

    fn fps_input() -> MoveInput {
        MoveInput {
            fps: true,
            ..Default::default()
        }
    }

    /// Saute (nouvel appui) et renvoie la hauteur atteinte.
    fn jump_peak(p: &mut Player, w: &World) -> f32 {
        let y0 = p.pos.y;
        let jump = MoveInput {
            jump: true,
            jump_pressed: true,
            ..fps_input()
        };
        p.update(w, &jump, TICK);
        let mut peak: f32 = 0.0;
        for _ in 0..ticks(400) {
            p.update(w, &fps_input(), TICK);
            peak = peak.max(p.pos.y - y0);
            if p.on_ground {
                break;
            }
        }
        peak
    }

    /// Saut accroupi : saut, puis accroupi maintenu en l'air. Les pieds passent 1,5 bloc
    /// (pas sans s'accroupir), et on se pose sur un obstacle de 1,5 bloc.
    #[test]
    fn crouch_jump_reaches_one_and_a_half_blocks() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        for _ in 0..ticks(64) {
            p.update(&w, &fps_input(), TICK);
        }
        let plain = jump_peak(&mut p, &w);
        assert!(plain < 1.5, "saut simple : {plain}");
        for _ in 0..ticks(512) {
            p.update(&w, &fps_input(), TICK);
        }
        let y0 = p.pos.y;
        let jump = MoveInput {
            jump: true,
            jump_pressed: true,
            ..fps_input()
        };
        let duck = MoveInput {
            sneak: true,
            jump: true,
            ..fps_input()
        };
        p.update(&w, &jump, TICK);
        let mut peak: f32 = 0.0;
        for _ in 0..ticks(400) {
            p.update(&w, &duck, TICK);
            peak = peak.max(p.pos.y - y0);
            if p.on_ground {
                break;
            }
        }
        assert!(peak > 1.55 && peak < 1.85, "saut accroupi : {peak}");
        assert!((p.pos.y - y0).abs() < 1e-3, "retombé au sol");
        // Sur un mur de 1,5 bloc (un bloc et une dalle), en avançant.
        let mut w = flat_world();
        for z in 6..11 {
            w.set(11, 11, z, BlockId::STONE);
            let slab = minelib_world::registry::registry()
                .by_key("slab:stone:bottom")
                .unwrap();
            w.set(11, 12, z, slab);
        }
        let mut p = Player::new(Vec3::new(10.69, 11.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2;
        for _ in 0..ticks(64) {
            p.update(&w, &fps_input(), TICK);
        }
        let fwd = |m: MoveInput| MoveInput { forward: 1.0, ..m };
        p.update(&w, &fwd(jump), TICK);
        let mut on_wall = false;
        for _ in 0..ticks(300) {
            p.update(&w, &fwd(duck), TICK);
            on_wall |= p.on_ground && (p.pos.y - 12.5).abs() < 1e-3;
        }
        assert!(on_wall, "monté sur le mur : {:?}", p.pos);
    }

    /// (v209) Le saut accroupi marche aussi hors mode FPS : s'accroupir en l'air replie les
    /// jambes, les pieds montent d'autant (la vue ne bouge pas).
    #[test]
    fn crouch_jump_works_in_every_mode() {
        let w = flat_world();
        let peak = |duck: bool| {
            let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
            for _ in 0..64 {
                p.update(&w, &MoveInput::default(), 1.0 / 64.0);
            }
            let y0 = p.pos.y;
            let jump = MoveInput {
                jump: true,
                jump_pressed: true,
                ..Default::default()
            };
            p.update(&w, &jump, 1.0 / 64.0);
            let air = MoveInput {
                sneak: duck,
                ..Default::default()
            };
            let mut top: f32 = 0.0;
            for _ in 0..128 {
                p.update(&w, &air, 1.0 / 64.0);
                top = top.max(p.pos.y - y0);
            }
            top
        };
        let (plain, ducked) = (peak(false), peak(true));
        assert!(
            ducked > plain + CROUCH_DROP * 0.9,
            "saut {plain}, saut accroupi {ducked}"
        );
    }

    /// Les joueurs sont solides entre eux : on ne se traverse pas, on monte sur une tête,
    /// mais un troisième glisse de la tête de celui qui est déjà perché.
    #[test]
    fn players_collide_stack_and_the_third_slides_off() {
        let w = flat_world();
        let a = Vec3::new(8.5, 11.0, 8.5);
        // On marche vers A : arrêté contre lui.
        let mut p = Player::new(Vec3::new(6.5, 11.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2;
        p.others = others_from(&[a]);
        let run = MoveInput {
            forward: 1.0,
            sprint: true,
            ..fps_input()
        };
        for _ in 0..ticks(512) {
            p.update(&w, &run, TICK);
        }
        assert!(
            (p.pos.x - (a.x - 2.0 * HALF_WIDTH)).abs() < 1e-3,
            "{:?}",
            p.pos
        );
        // B tombe sur la tête de A : il y tient.
        let mut b = Player::new(a + Vec3::Y * 3.0);
        b.others = others_from(&[a]);
        for _ in 0..ticks(256) {
            b.update(&w, &fps_input(), TICK);
        }
        assert!(
            b.on_ground && (b.pos.y - (a.y + HEIGHT)).abs() < 1e-3,
            "{:?}",
            b.pos
        );
        // C tombe sur la tête de B (perché sur A), un peu décalé : il glisse et finit au sol,
        // du côté où il était.
        let mut c = Player::new(b.pos + Vec3::new(0.1, 3.0, 0.0));
        c.others = others_from(&[a, b.pos]);
        assert!(c.others[1].stacked && !c.others[0].stacked);
        for _ in 0..ticks(512) {
            c.update(&w, &fps_input(), TICK);
        }
        assert!(
            c.on_ground && (c.pos.y - 11.0).abs() < 1e-3,
            "au sol : {:?}",
            c.pos
        );
        assert!(
            c.pos.x > a.x + 2.0 * HALF_WIDTH - 1e-3,
            "du côté le plus proche"
        );
        // Deux joueurs l'un dans l'autre (même point d'apparition) peuvent se séparer.
        let mut d = Player::new(a + Vec3::new(0.1, 0.0, 0.0));
        d.yaw = std::f32::consts::FRAC_PI_2;
        d.others = others_from(&[a]);
        for _ in 0..ticks(256) {
            d.update(&w, &run, TICK);
        }
        assert!(d.pos.x > a.x + 1.0, "{:?}", d.pos);
    }

    /// (v500) « En /gm 1 pas de hitbox, par contre on peut monter sur le crâne des autres avec
    /// les mêmes règles » : avec `heads_only`, on traverse un joueur en marchant, mais on tient
    /// debout sur sa tête en y tombant ; et le troisième d'une pile y glisse, comme en survie.
    /// Et (v500) le corps d'un Évidé (`mobs`) arrête comme un mur.
    #[test]
    fn in_creative_players_are_crossed_but_their_heads_hold() {
        let w = flat_world();
        let a = Vec3::new(8.5, 11.0, 8.5);
        let run = MoveInput {
            forward: 1.0,
            sprint: true,
            ..fps_input()
        };
        // On marche à travers A.
        let mut p = Player::new(Vec3::new(6.5, 11.0, 8.5));
        p.yaw = std::f32::consts::FRAC_PI_2;
        p.others = others_from(&[a]);
        p.heads_only = true;
        for _ in 0..ticks(256) {
            p.update(&w, &run, TICK);
        }
        assert!(p.pos.x > a.x + 1.0, "traversé : {:?}", p.pos);
        // B tombe sur la tête de A : il y tient.
        let mut b = Player::new(a + Vec3::Y * 3.0);
        b.others = others_from(&[a]);
        b.heads_only = true;
        for _ in 0..ticks(256) {
            b.update(&w, &fps_input(), TICK);
        }
        assert!(
            b.on_ground && (b.pos.y - (a.y + HEIGHT)).abs() < 1e-3,
            "{:?}",
            b.pos
        );
        // C tombe sur B, perché sur A : il glisse et finit au sol.
        let mut c = Player::new(b.pos + Vec3::new(0.1, 3.0, 0.0));
        c.others = others_from(&[a, b.pos]);
        c.heads_only = true;
        for _ in 0..ticks(512) {
            c.update(&w, &fps_input(), TICK);
        }
        assert!(
            c.on_ground && (c.pos.y - 11.0).abs() < 1e-3,
            "au sol : {:?}",
            c.pos
        );
        // Un Évidé devant : arrêté contre son corps, comme contre un mur.
        let mut q = Player::new(Vec3::new(6.5, 11.0, 8.5));
        q.yaw = std::f32::consts::FRAC_PI_2;
        let h = Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH);
        q.mobs = vec![(a - h, a + h + Vec3::Y * 3.5)];
        for _ in 0..ticks(512) {
            q.update(&w, &run, TICK);
        }
        assert!(
            (q.pos.x - (a.x - 2.0 * HALF_WIDTH)).abs() < 1e-3,
            "{:?}",
            q.pos
        );
    }

    /// (v495) « Quand un 3e joueur monte sur la tête de deux autres déjà empilés, il doit
    /// glisser […] et il ne doit pas pouvoir sauter » (Viendax) : en appuyant sur saut sans
    /// arrêt, il ne monte jamais plus haut que la tête du deuxième et finit au sol ; et c'est
    /// pareil quand le deuxième est en plein saut au-dessus du premier.
    #[test]
    fn the_third_on_a_stack_never_jumps_from_it() {
        let w = flat_world();
        let a = Vec3::new(8.5, 11.0, 8.5);
        for lift in [0.0, 0.8, 1.4] {
            // B sur la tête de A, debout (0) ou en l'air au-dessus (saut depuis sa tête).
            let b = a + Vec3::Y * (HEIGHT + lift);
            let head = b.y + HEIGHT;
            let mut c = Player::new(b + Vec3::new(0.05, 2.5, 0.0));
            c.others = others_from(&[a, b]);
            assert!(c.others[1].stacked, "B perché (en l'air de {lift})");
            let (mut touched, mut top) = (false, f32::MIN);
            for i in 0..ticks(1024) {
                let m = MoveInput {
                    jump: true,
                    jump_pressed: i % 2 == 0,
                    ..fps_input()
                };
                c.update(&w, &m, TICK);
                touched |= (c.pos.y - head).abs() < 1e-3;
                if touched {
                    top = top.max(c.pos.y);
                    assert!(
                        !(c.on_ground && c.pos.y > head - 0.5),
                        "debout sur B (en l'air de {lift}) : {:?}",
                        c.pos
                    );
                }
            }
            assert!(
                touched,
                "C est bien passé sur la tête de B (en l'air de {lift})"
            );
            assert!(
                top < head + 0.01,
                "C a sauté de la tête de B (en l'air de {lift}) : {top} > {head}"
            );
            assert!(c.pos.y < a.y + 1.6, "C finit en bas : {:?}", c.pos);
        }
    }

    #[test]
    fn fps_ground_speed_and_jump_like_cs() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        let run = MoveInput {
            forward: 1.0,
            sprint: true,
            ..fps_input()
        };
        for _ in 0..ticks(512) {
            p.update(&w, &run, TICK);
            p.pos.x = 8.5;
            p.pos.z = 8.5;
            assert!(p.ground_speed() <= FPS_SPRINT + 1e-3);
        }
        assert!(p.ground_speed() > FPS_SPRINT * 0.99, "{}", p.ground_speed());
        // Friction : arrêt en moins d'une demi-seconde.
        for _ in 0..ticks(64) {
            p.update(&w, &fps_input(), TICK);
        }
        assert_eq!(p.ground_speed(), 0.0);
        // Saut de 57 unités (≈ 1,45 bloc) reposé.
        let h = jump_peak(&mut p, &w);
        assert!((1.40..1.50).contains(&h), "saut = {h}");
        // Garder la touche enfoncée ne ressaute pas : il faut réappuyer.
        let hold = MoveInput {
            jump: true,
            ..fps_input()
        };
        for _ in 0..ticks(256) {
            p.update(&w, &hold, TICK);
            assert!(p.on_ground, "saut sans nouvel appui");
        }
    }

    #[test]
    fn tired_legs_jump_lower_and_recover() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        for _ in 0..ticks(8) {
            p.update(&w, &fps_input(), TICK);
        }
        let fresh = jump_peak(&mut p, &w);
        // Ressauter tout de suite à l'atterrissage : plus bas, de plus en plus.
        let second = jump_peak(&mut p, &w);
        let third = jump_peak(&mut p, &w);
        assert!(second < fresh * 0.95, "{fresh} puis {second}");
        assert!(third < fresh * 0.95, "{fresh} puis {third}");
        assert!(p.stamina > 0.0);
        // Deux secondes de repos : les jambes récupèrent.
        for _ in 0..ticks(256) {
            p.update(&w, &fps_input(), TICK);
        }
        assert_eq!(p.stamina, 0.0);
        let rested = jump_peak(&mut p, &w);
        assert!((rested - fresh).abs() < 0.02, "{fresh} / {rested}");
    }

    #[test]
    fn bunny_hop_with_air_strafe_gains_speed_but_landing_slows() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        let run = MoveInput {
            forward: 1.0,
            sprint: true,
            ..fps_input()
        };
        for _ in 0..ticks(512) {
            p.update(&w, &run, TICK);
            p.pos.x = 8.5;
            p.pos.z = 8.5;
        }
        let start = p.ground_speed();
        assert!(start > FPS_SPRINT * 0.99);
        // Bunny hop : saut à chaque atterrissage, décalage à droite en tournant la souris
        // pour garder la direction voulue perpendiculaire à la vitesse.
        for _ in 0..(128 * 4) {
            p.yaw = p.vel.x.atan2(-p.vel.z);
            let m = MoveInput {
                strafe: 1.0,
                sprint: true,
                jump: true,
                jump_pressed: p.on_ground,
                ..fps_input()
            };
            p.update(&w, &m, TICK);
            // Large monde plat : on revient au centre pour rester sur le sol chargé.
            p.pos.x = 8.5;
            p.pos.z = 8.5;
        }
        let hopped = p.ground_speed();
        assert!(hopped > start * 1.3, "bunny hop : {start} → {hopped}");
        // Atterrir sans ressauter : fatigue + friction, la vitesse s'effondre.
        for _ in 0..ticks(200) {
            p.update(&w, &fps_input(), TICK);
            if p.on_ground {
                break;
            }
            p.pos.x = 8.5;
            p.pos.z = 8.5;
        }
        for _ in 0..ticks(16) {
            p.update(&w, &fps_input(), TICK);
            p.pos.x = 8.5;
            p.pos.z = 8.5;
        }
        assert!(p.ground_speed() < hopped * 0.5);
    }

    /// (v179) Accroupi, on passe sous 1,5 bloc (dans tous les modes) ; debout, non ; et
    /// dessous, on ne se relève pas tant que la place manque.
    #[test]
    fn crouching_passes_under_one_and_a_half_blocks() {
        let mut w = flat_world();
        let top_slab = minelib_world::registry::registry()
            .by_key("slab:stone:top")
            .unwrap();
        // Plafond à 12,5 (dalles du haut en y = 12) au-dessus de z = 0..6 : 1,5 bloc de
        // place au-dessus du sol (11).
        for z in 0..6 {
            for x in 0..16 {
                w.set(x, 12, z, top_slab);
            }
        }
        for fps in [false, true] {
            // Regard vers −z (lacet nul) : vers le passage.
            let mut p = Player::new(Vec3::new(8.5, 11.0, 7.5));
            p.yaw = 0.0;
            let walk = MoveInput {
                forward: 1.0,
                fps,
                ..Default::default()
            };
            for _ in 0..ticks(256) {
                p.update(&w, &walk, TICK);
            }
            assert!(
                p.pos.z >= 6.0 + HALF_WIDTH - 1e-3,
                "debout, on passe ({fps}) : {}",
                p.pos.z
            );
            let duck = MoveInput {
                sneak: true,
                ..walk
            };
            for _ in 0..ticks(512) {
                p.update(&w, &duck, TICK);
            }
            assert!(
                p.pos.z < 5.0,
                "accroupi, on ne passe pas ({fps}) : {}",
                p.pos.z
            );
            assert!(p.pos.y + p.height() <= 12.5 + 1e-3);
            // Sous le plafond, sans s'accroupir : on reste accroupi.
            let stand = MoveInput {
                fps,
                ..Default::default()
            };
            for _ in 0..ticks(128) {
                p.update(&w, &stand, TICK);
            }
            assert!(
                p.crouch > 0.99,
                "relevé sous le plafond ({fps}) : {}",
                p.crouch
            );
            assert!(p.pos.y + p.height() <= 12.5 + 1e-3);
            // Ressorti du passage (en reculant), on se relève.
            let back = MoveInput {
                forward: -1.0,
                fps,
                ..Default::default()
            };
            for _ in 0..ticks(1024) {
                p.update(&w, &back, TICK);
            }
            assert!(p.pos.z > 6.3, "ressorti ({fps}) : {}", p.pos.z);
            for _ in 0..ticks(128) {
                p.update(&w, &stand, TICK);
            }
            assert!(
                p.crouch < 0.01,
                "toujours accroupi dehors ({fps}) : {}",
                p.crouch
            );
        }
    }

    /// (v309) « Collé contre le sol, le sneak doit rester en sneak en fly » : en vol, *Accroupi*
    /// tenu fait descendre ; posé sur le sol, on y est accroupi et on le reste tant que la
    /// touche est tenue (posture, vitesse accroupie, le bord retient), sans repartir en l'air ni
    /// se relever. Lâchée, on se relève et l'on vole de nouveau.
    #[test]
    fn flying_against_the_ground_sneaking_stays_sneaking() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 14.0, 8.5));
        p.flying = true;
        p.yaw = 0.0;
        let sneak = MoveInput {
            sneak: true,
            up: -1.0,
            ..Default::default()
        };
        // En l'air : la descente, pas accroupi.
        for _ in 0..ticks(16) {
            p.update(&w, &sneak, TICK);
        }
        assert!(p.pos.y < 14.0 && !p.on_ground);
        assert!(p.crouch < 0.01, "accroupi en l'air : {}", p.crouch);
        // Jusqu'au sol (11), puis deux secondes collé contre lui : accroupi, et il le reste.
        for _ in 0..ticks(512) {
            p.update(&w, &sneak, TICK);
        }
        assert!(p.on_ground && (p.pos.y - 11.0).abs() < 1e-3, "{} {}", p.pos.y, p.on_ground);
        let mut lowest = 1.0f32;
        for _ in 0..ticks(256) {
            p.update(&w, &sneak, TICK);
            lowest = lowest.min(p.crouch);
        }
        assert!(lowest > 0.99, "relevé au sol : {lowest}");
        assert!(p.flying, "le vol reste choisi");
        // En avançant : à la vitesse accroupie, et le bord du sol retient.
        let walk = MoveInput {
            forward: 1.0,
            ..sneak
        };
        let z0 = p.pos.z;
        for _ in 0..ticks(128) {
            p.update(&w, &walk, TICK);
        }
        let moved = z0 - p.pos.z;
        assert!(moved > SNEAK * 0.5 && moved < SNEAK * 1.2, "{moved} blocs en une seconde");
        assert!(p.crouch > 0.99);
        // Lâchée : on se relève, et l'on vole (Saut fait monter).
        let up = MoveInput {
            up: 1.0,
            jump: true,
            ..Default::default()
        };
        for _ in 0..ticks(128) {
            p.update(&w, &up, TICK);
        }
        assert!(p.crouch < 0.01 && p.pos.y > 11.5, "{} {}", p.crouch, p.pos.y);
    }

    /// (v247) « La toute fin de l'animation pour se mettre accroupi est trop longue » : en
    /// construction comme en mode FPS, la boîte arrive à 1,5 bloc en 0,2 à 0,3 s (avant : la posture
    /// suivait la cible sans jamais l'atteindre, une demi-seconde pour passer sous 1,5 bloc),
    /// et se relever est aussi court.
    #[test]
    fn crouching_ends_quickly_enough_to_pass_under_one_and_a_half_blocks() {
        let w = flat_world();
        for fps in [false, true] {
            let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
            let duck = MoveInput {
                sneak: true,
                fps,
                ..Default::default()
            };
            let mut t = 0.0;
            while p.height() > HEIGHT - CROUCH_DROP {
                p.update(&w, &duck, TICK);
                t += TICK;
                assert!(t < 0.3, "pas encore accroupi ({fps}) : {}", p.crouch);
            }
            assert_eq!(p.crouch, 1.0);
            let stand = MoveInput {
                fps,
                ..Default::default()
            };
            let mut t = 0.0;
            while p.crouch > 0.0 {
                p.update(&w, &stand, TICK);
                t += TICK;
                assert!(t < 0.3, "pas encore relevé ({fps}) : {}", p.crouch);
            }
        }
    }

    #[test]
    fn crouching_slows_down_at_once() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        let run = MoveInput {
            forward: 1.0,
            sprint: true,
            ..fps_input()
        };
        for _ in 0..ticks(256) {
            p.update(&w, &run, TICK);
            p.pos.x = 8.5;
            p.pos.z = 8.5;
        }
        let duck = MoveInput { sneak: true, ..run };
        p.update(&w, &duck, TICK);
        assert!(
            p.ground_speed() <= FPS_SPRINT * cs::DUCK_MULT + 1e-3,
            "{}",
            p.ground_speed()
        );
        // On continue d'avancer accroupi, à la vitesse d'accroupi.
        for _ in 0..ticks(256) {
            p.update(&w, &duck, TICK);
            p.pos.x = 8.5;
            p.pos.z = 8.5;
        }
        assert!(
            p.ground_speed() > FPS_SPRINT * cs::DUCK_MULT * 0.95,
            "accroupi immobile : {}",
            p.ground_speed()
        );
        // Et en repartant de l'arrêt.
        let mut q = Player::new(Vec3::new(8.5, 11.0, 8.5));
        for _ in 0..ticks(256) {
            q.update(&w, &duck, TICK);
            q.pos.x = 8.5;
            q.pos.z = 8.5;
        }
        assert!(q.ground_speed() > FPS_SPRINT * cs::DUCK_MULT * 0.95);
    }

    #[test]
    fn crouch_spam_tires_the_legs() {
        let w = flat_world();
        let mut p = Player::new(Vec3::new(8.5, 11.0, 8.5));
        for i in 0..8 {
            let m = MoveInput {
                sneak: i % 2 == 0,
                ..fps_input()
            };
            for _ in 0..ticks(4) {
                p.update(&w, &m, TICK);
            }
        }
        assert!(p.duck_speed < cs::DUCK_SPEED_MAX - 5.0, "{}", p.duck_speed);
        for _ in 0..ticks(384) {
            p.update(&w, &fps_input(), TICK);
        }
        assert_eq!(p.duck_speed, cs::DUCK_SPEED_MAX);
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    /// Touche d'avance tenue longtemps puis relâchée : le joueur s'arrête tout de suite
    /// (moins d'un demi-bloc de glisse, à l'arrêt en moins de 0,4 s), en FPS comme en
    /// construction.
    #[test]
    fn flight_and_build_walking_stop_dead_when_the_keys_are_released() {
        let mut w = World::new(0);
        for x in -2..2 {
            for z in -80..4 {
                w.insert_empty(minelib_world::ChunkPos { x, z });
            }
        }
        for x in -20..20 {
            for z in -1200..40 {
                w.set(x, 60, z, minelib_world::BlockId::STONE);
            }
        }
        let dt = crate::session::SIM_TICK;
        // (vol, saut tenu, glissade permise en blocs)
        for (flying, jump, slack) in [(true, false, 1.0), (false, false, 0.3), (false, true, 1.0)] {
            let mut p = Player::new(Vec3::new(0.5, if flying { 70.0 } else { 61.0 }, 0.5));
            p.pitch = 0.0;
            p.flying = flying;
            let go = MoveInput {
                forward: 1.0,
                sprint: true,
                jump,
                ..Default::default()
            };
            let stop = MoveInput {
                jump,
                ..Default::default()
            };
            for _ in 0..(256 * 30) {
                p.update(&w, &go, dt);
            }
            let (at, speed) = (p.pos, p.ground_speed());
            assert!(
                speed > if flying { 29.0 } else { 6.0 },
                "pleine vitesse : {speed}"
            );
            let mut stopped = None;
            for i in 0..256 {
                p.update(&w, &stop, dt);
                if stopped.is_none() && p.ground_speed() < 0.05 {
                    stopped = Some(i as f32 * dt);
                }
            }
            let slid = Vec3::new(p.pos.x - at.x, 0.0, p.pos.z - at.z).length();
            assert!(
                slid < slack && stopped.is_some_and(|t| t < 0.6),
                "vol {flying}, saut {jump} : glisse {slid} blocs, arrêt {stopped:?}"
            );
        }
    }

    /// Vol : un appui bref avance peu (on peut s'approcher d'un mur sans le percuter),
    /// lâcher les touches arrête sur place, la pleine vitesse vient vite quand même, et
    /// rien ne ralentit près des blocs : le long d'un mur on garde toute sa vitesse.
    /// (v378) « Je peux mettre un plafond de vol si tu veux » — « oui » : en volant vers le
    /// haut (ou en mode fantôme), on s'arrête à `CEILING`, la hauteur que `/tp` accepte au
    /// plus ; on y vole encore de côté, et on en redescend.
    #[test]
    fn nobody_flies_above_the_ceiling() {
        let mut w = World::new(0);
        for x in -4..4 {
            for z in -4..4 {
                w.insert_empty(minelib_world::ChunkPos { x, z });
            }
        }
        let dt = crate::session::SIM_TICK;
        for noclip in [false, true] {
            let mut p = Player::new(Vec3::new(0.5, CEILING - 6.0, 0.5));
            p.pitch = 0.0;
            p.flying = true;
            p.noclip = noclip;
            let up = MoveInput {
                up: 1.0,
                sprint: true,
                ..Default::default()
            };
            let mut top = p.pos.y;
            for _ in 0..(3.0 / dt) as usize {
                p.update(&w, &up, dt);
                assert!(p.pos.y <= CEILING, "{}", p.pos.y);
                top = top.max(p.pos.y);
            }
            assert_eq!((p.pos.y, top), (CEILING, CEILING), "fantôme {noclip}");
            assert!(p.vel.y <= 0.0);
            // De côté, sous le plafond : comme ailleurs.
            let x0 = p.pos.x;
            let side = MoveInput {
                strafe: 1.0,
                up: 1.0,
                ..Default::default()
            };
            for _ in 0..(1.0 / dt) as usize {
                p.update(&w, &side, dt);
            }
            assert!((p.pos.x - x0).abs() > 5.0 && p.pos.y == CEILING, "{:?}", p.pos);
            // Et on en redescend.
            let down = MoveInput {
                up: -1.0,
                ..Default::default()
            };
            for _ in 0..(1.0 / dt) as usize {
                p.update(&w, &down, dt);
            }
            assert!(p.pos.y < CEILING - 5.0, "{}", p.pos.y);
        }
        // Posé plus haut par une vieille sauvegarde : ramené au plafond au premier pas.
        let mut p = Player::new(Vec3::new(0.5, 9000.0, 0.5));
        p.flying = true;
        p.update(&w, &MoveInput::default(), dt);
        assert_eq!(p.pos.y, CEILING);
        // La hauteur que /tp accepte (session.rs, relais).
        assert_eq!(CEILING, 4096.0);
    }

    #[test]
    fn flying_taps_move_little_and_releasing_stops_on_the_spot() {
        let mut w = World::new(0);
        for x in -2..2 {
            for z in -8..2 {
                w.insert_empty(minelib_world::ChunkPos { x, z });
            }
        }
        let dt = crate::session::SIM_TICK;
        let go = MoveInput {
            forward: 1.0,
            sprint: true,
            ..Default::default()
        };
        let start = || {
            let mut p = Player::new(Vec3::new(0.5, 70.0, 0.5));
            p.pitch = 0.0;
            p.flying = true;
            p
        };
        // (durée de l'appui en courant, chemin parcouru au plus, en blocs)
        for (tap, most) in [(0.1, 0.4), (0.15, 0.8), (0.2, 1.3), (0.3, 2.9)] {
            let mut p = start();
            for _ in 0..(tap / dt) as usize {
                p.update(&w, &go, dt);
            }
            let at = p.pos;
            p.update(&w, &MoveInput::default(), dt);
            assert_eq!(p.vel, Vec3::ZERO, "arrêt sur place");
            for _ in 0..64 {
                p.update(&w, &MoveInput::default(), dt);
            }
            assert_eq!(p.pos, at, "plus aucun déplacement après le relâchement");
            let moved = 0.5 - p.pos.z;
            assert!(
                moved > 0.05 && moved < most,
                "appui de {tap} s : {moved} bloc"
            );
        }
        // Pleine vitesse en moins de 0,7 s.
        let mut p = start();
        for _ in 0..(0.7 / dt) as usize {
            p.update(&w, &go, dt);
        }
        assert!(p.vel.length() > 29.0, "{}", p.vel.length());
        // Sans courir : comme avant (10 blocs/s atteints en un quart de seconde).
        let mut p = start();
        let walk = MoveInput {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..(0.25 / dt) as usize {
            p.update(&w, &walk, dt);
        }
        assert!(p.vel.length() > 10.0, "{}", p.vel.length());
        // Le long d'un mur, en appuyant aussi vers lui : rien ne ralentit.
        for z in -100..10 {
            for y in 60..80 {
                w.set(2, y, z, minelib_world::BlockId::STONE);
            }
        }
        let mut p = Player::new(Vec3::new(1.0, 70.0, 5.5));
        p.pitch = 0.0;
        p.flying = true;
        let along = MoveInput {
            forward: 1.0,
            strafe: 1.0,
            sprint: true,
            ..Default::default()
        };
        for _ in 0..384 {
            p.update(&w, &along, dt);
        }
        assert!((p.pos.x + HALF_WIDTH - 2.0).abs() < 1e-3, "contre le mur");
        assert!(p.vel.z < -21.0, "vitesse le long du mur : {}", p.vel.z);
        // Droit vers un mur, touche gardée : pleine vitesse jusqu'au contact.
        let mut w = World::new(0);
        for x in -2..2 {
            for z in -4..2 {
                w.insert_empty(minelib_world::ChunkPos { x, z });
            }
        }
        for x in -8..8 {
            for y in 60..80 {
                w.set(x, y, -30, minelib_world::BlockId::STONE);
            }
        }
        let mut p = start();
        let mut fastest: f32 = 0.0;
        for _ in 0..512 {
            p.update(&w, &go, dt);
            if p.pos.z - HALF_WIDTH + 29.0 < 1.0 {
                fastest = fastest.max(-p.vel.z);
            }
        }
        assert!((p.pos.z - HALF_WIDTH + 29.0).abs() < 1e-3, "au contact");
        assert!(fastest > 29.0, "à un bloc du mur : {fastest} blocs/s");
    }

    /// (v172) « Avancer » lâchée pendant qu'une autre touche de déplacement reste tenue
    /// (de côté) : le joueur cesse d'avancer comme si tout était lâché, en vol, au sol et
    /// en plein saut. Mesuré avant dans les parties du joueur : jusqu'à 4,5 blocs en vol,
    /// 0,7 bloc en sautant ; et 0,6 bloc en lâchant tout en plein saut.
    #[test]
    fn a_released_direction_stops_even_with_another_key_held() {
        let mut w = World::new(0);
        for x in -4..4 {
            for z in -80..4 {
                w.insert_empty(minelib_world::ChunkPos { x, z });
            }
        }
        for x in -60..60 {
            for z in -1200..40 {
                w.set(x, 60, z, minelib_world::BlockId::STONE);
            }
        }
        let dt = crate::session::SIM_TICK;
        // (vol, saut tenu, chemin permis vers l'avant après le relâchement, en blocs)
        for (flying, jump, most) in [(true, false, 0.1), (false, false, 0.3), (false, true, 0.3)] {
            let mut p = Player::new(Vec3::new(0.5, if flying { 70.0 } else { 61.0 }, 0.5));
            p.pitch = 0.0;
            p.flying = flying;
            let go = MoveInput {
                forward: 1.0,
                strafe: 1.0,
                sprint: true,
                jump,
                ..Default::default()
            };
            let side = MoveInput {
                strafe: 1.0,
                sprint: true,
                jump,
                ..Default::default()
            };
            for _ in 0..(64 * 3) {
                p.update(&w, &go, dt);
            }
            // En plein saut au moment du relâchement (le cas mesuré).
            if jump {
                for _ in 0..64 {
                    if !p.on_ground && p.vel.y > 0.0 {
                        break;
                    }
                    p.update(&w, &go, dt);
                }
                assert!(!p.on_ground, "en l'air");
            }
            let at = p.pos.z;
            for _ in 0..64 {
                p.update(&w, &side, dt);
            }
            // Avancer = vers les z négatifs (regard vers -z).
            let fwd = at - p.pos.z;
            assert!(fwd < most, "vol {flying}, saut {jump} : {fwd} bloc vers l'avant");
            // Et l'on continue bien de côté.
            assert!(p.vel.x > 3.0, "vol {flying}, saut {jump} : de côté {}", p.vel.x);
        }
        // Tout lâché en plein saut : arrêt comme au sol.
        let mut p = Player::new(Vec3::new(0.5, 61.0, 0.5));
        p.pitch = 0.0;
        let go = MoveInput {
            forward: 1.0,
            sprint: true,
            jump: true,
            ..Default::default()
        };
        for _ in 0..(64 * 3) {
            p.update(&w, &go, dt);
        }
        for _ in 0..64 {
            if !p.on_ground && p.vel.y > 0.0 {
                break;
            }
            p.update(&w, &go, dt);
        }
        let at = p.pos.z;
        for _ in 0..64 {
            p.update(&w, &MoveInput::default(), dt);
        }
        assert!(at - p.pos.z < 0.3, "saut lâché : {} bloc", at - p.pos.z);
    }

    /// Journal des arrêts : la distance au mur devant le joueur (en vol, tout obstacle ;
    /// à pied, seulement ce qu'on ne peut pas sauter).
    #[test]
    fn the_stop_log_knows_how_far_the_wall_ahead_is() {
        use minelib_world::BlockId;
        let mut w = World::new(0);
        w.insert_empty(minelib_world::ChunkPos { x: 0, z: 0 });
        for z in 0..16 {
            for x in 0..16 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        // Mur de trois blocs en z = 2 (face en z = 3), bloc isolé d'un de haut en z = 6.
        for y in 11..14 {
            w.set(8, y, 2, BlockId::STONE);
        }
        w.set(8, 11, 6, BlockId::STONE);
        // (Le joueur regarde vers −Z.)
        let mut p = Player::new(Vec3::new(8.5, 11.0, 9.5));
        p.pitch = 0.0;
        let d = p.obstacle_ahead(&w, 8.0).expect("mur devant");
        assert!((d - (9.5 - HALF_WIDTH - 3.0)).abs() < 1e-3, "à pied : {d}");
        p.flying = true;
        let d = p.obstacle_ahead(&w, 8.0).expect("bloc devant");
        assert!((d - (9.5 - HALF_WIDTH - 7.0)).abs() < 1e-3, "en vol : {d}");
        assert!(
            p.obstacle_ahead(&w, 1.0).is_none(),
            "rien à moins d'un bloc"
        );
    }

    #[test]
    fn the_player_stops_right_after_a_long_run() {
        let mut w = World::new(0);
        // (Le joueur regarde vers −Z.)
        for x in -2..2 {
            for z in -40..4 {
                w.insert_empty(minelib_world::ChunkPos { x, z });
            }
        }
        for x in -20..20 {
            for z in -600..40 {
                w.set(x, 60, z, minelib_world::BlockId::STONE);
            }
        }
        for fps in [true, false] {
            let mut p = Player::new(Vec3::new(0.5, 61.0, 0.5));
            p.pitch = 0.0;
            let dt = 1.0 / 128.0;
            let go = MoveInput {
                forward: 1.0,
                fps,
                ..Default::default()
            };
            let stop = MoveInput {
                fps,
                ..Default::default()
            };
            for _ in 0..(128 * 20) {
                p.update(&w, &go, dt);
            }
            let at = p.pos;
            let mut stopped = None;
            for i in 0..(128 * 3) {
                p.update(&w, &stop, dt);
                if stopped.is_none() && Vec3::new(p.vel.x, 0.0, p.vel.z).length() < 0.05 {
                    stopped = Some(i as f32 * dt);
                }
            }
            assert!(p.on_ground && at.z < -40.0, "il a bien couru : {at:?}");
            assert!(stopped.is_some_and(|t| t < 0.15), "fps {fps} : {stopped:?}");
            assert!((p.pos - at).length() < 0.3, "fps {fps}");
        }
    }
}
