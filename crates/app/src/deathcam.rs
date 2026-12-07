//! (v474) La caméra de fin de manche du mode FPS : mort, plus personne de son équipe à regarder,
//! la bombe posée. « Quand je suis le dernier à mourir et que la bombe va exploser, je dois avoir
//! une caméra qui peut tourner, une vue de haut : quand je tourne avec ma souris, je descends du
//! côté où je tourne. La caméra ne peut pas aller dans les blocs : elle se rapproche du joueur si
//! elle avait dû être dans les blocs » ; « je ne dois pas pouvoir retourner à l'envers en allant
//! vers le haut, la caméra, elle bloque au-dessus de la bombe » (Viendax, 7 décembre).
//!
//! Elle est sur une coupole au-dessus de la bombe, à `DIST` blocs d'elle, et la regarde. Elle part
//! de tout en haut, le haut de l'écran là où il regardait. La souris la fait glisser sur la
//! coupole du côté où elle va : à droite, elle descend à droite (à gauche, à gauche) ; vers le bas
//! de l'écran, elle descend de ce côté-là ; vers le haut, elle remonte, jusqu'au-dessus de la
//! bombe, où elle s'arrête (passée de l'autre côté, l'image se retournerait). Elle ne descend pas
//! à moins de `LOWEST` au-dessus de l'horizon ; plus bas que `PUSH_FROM` du haut, elle tourne
//! autour de la bombe. Tout en haut, l'image garde son sens (le haut de l'écran, `head`) ; en
//! descendant, elle se met droite (l'horizon à plat dès `LEVEL_AT` du haut), jamais la tête en
//! bas. Un bloc plein entre la bombe et elle : elle se met devant, plus près de la bombe, tout de
//! suite ; quand il n'y est plus, elle repart doucement (comme la caméra F5).

use glam::{Mat4, Quat, Vec2, Vec3};
use minelib_world::World;

/// Distance de la caméra au centre de la coupole (blocs), quand rien ne la gêne.
pub const DIST: f32 = 10.0;
/// Le centre de la coupole : un peu au-dessus de la bombe (au milieu d'elle, posée au sol).
const ABOVE_BOMB: f32 = 0.4;
/// Le plus bas qu'elle descend : sa hauteur au-dessus de l'horizon, vue de la bombe (radians :
/// 10°).
const LOWEST: f32 = 0.1745;
/// Devant un bloc plein, elle s'arrête à `MARGIN` de lui ; jamais plus près du centre que
/// `NEAREST` (les mêmes que la caméra F5).
const MARGIN: f32 = 0.25;
const NEAREST: f32 = 0.3;
/// Vitesse à laquelle elle repart vers `DIST` (par seconde, comme la caméra F5).
const RELEASE: f32 = 6.0;
/// Angle depuis le haut où l'image est tout à fait droite (radians : 50°).
const LEVEL_AT: f32 = 0.873;
/// Au-delà de cet écart du haut (sinus de l'angle : 25°), ce qui la mènerait du côté de `head` la
/// fait tourner autour de la bombe ; en deçà, c'est retenu (tout près du haut, tourner autour
/// d'elle ferait tourner l'image sur elle-même à toute vitesse).
const PUSH_FROM: f32 = 0.4226;
/// Un geste de la souris est fait par pas de cette taille au plus (radians).
const STEP: f32 = 0.05;

/// La caméra de haut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeathCam {
    /// Le centre de la coupole : la bombe.
    center: Vec3,
    /// Sa place sur la coupole, vue d'au-dessus : du centre vers elle, à plat (x, z), de
    /// longueur le sinus de l'angle depuis le haut (0 : tout en haut ; au plus `rim()`).
    at: Vec2,
    /// Le haut de l'écran vu de tout en haut (à plat, unitaire). Elle reste du côté opposé ou sur
    /// les côtés (`at · head <= 0`) : jamais de ce côté-là, où l'image se retournerait.
    head: Vec2,
    /// Distance au centre : rapprochée tout de suite par un bloc, elle repart doucement.
    dist: f32,
}

/// Le plus loin du haut (sinus de l'angle depuis le haut) : `LOWEST` au-dessus de l'horizon.
fn rim() -> f32 {
    LOWEST.cos()
}

impl DeathCam {
    /// Au-dessus de la bombe posée en `bomb`, tout en haut, le haut de l'écran vers `yaw` (là où
    /// il regardait) ; elle part de tout près d'elle et monte à sa place (`update`).
    pub fn over_bomb(yaw: f32, bomb: Vec3) -> Self {
        Self {
            center: bomb + Vec3::Y * ABOVE_BOMB,
            at: Vec2::ZERO,
            head: Vec2::new(yaw.sin(), -yaw.cos()),
            dist: NEAREST,
        }
    }

    /// Est-elle au-dessus de la bombe posée en `bomb` ?
    pub fn over(&self, bomb: Vec3) -> bool {
        self.center.distance(bomb + Vec3::Y * ABOVE_BOMB) < 0.5
    }

    /// Du centre vers la caméra (unitaire).
    fn dir(&self) -> Vec3 {
        let y = (1.0 - self.at.length_squared()).max(0.0).sqrt();
        Vec3::new(self.at.x, y, self.at.y)
    }

    /// Du centre vers elle, le haut et la droite de l'écran. Le haut est entre `head` (tout en
    /// haut) et le haut du monde (l'horizon à plat, dès `LEVEL_AT` du haut).
    fn frame(&self) -> (Vec3, Vec3, Vec3) {
        let dir = self.dir();
        let from_top = dir.y.clamp(-1.0, 1.0).acos();
        let c = 1.0 - smoothstep(0.0, LEVEL_AT, from_top);
        let head = Vec3::new(self.head.x, 0.0, self.head.y);
        let hint = Vec3::Y * (1.0 - c) + head * c;
        // Jamais nul : derrière ou sur ses côtés, `head` et le haut du monde ne se contrarient
        // pas.
        let up = (hint - dir * hint.dot(dir)).normalize_or(head);
        (dir, up, (-dir).cross(up))
    }

    /// La souris : `dx` vers la droite, `dy` vers le bas de l'écran (en radians, ceux qui
    /// tourneraient la tête : `Player::rotate`). La caméra glisse d'autant sur la coupole, de
    /// ce côté-là de l'écran.
    pub fn turn(&mut self, dx: f32, dy: f32) {
        let total = (dx * dx + dy * dy).sqrt();
        if !total.is_finite() || total < 1e-6 {
            return;
        }
        let n = (total / STEP).ceil().clamp(1.0, 512.0);
        let (sx, sy) = (dx / n, dy / n);
        for _ in 0..n as usize {
            let (dir, up, right) = self.frame();
            let step = right * sx - up * sy;
            let a = step.length();
            if a < 1e-9 {
                continue;
            }
            let to = Quat::from_axis_angle(dir.cross(step / a).normalize(), a) * dir;
            self.place(Vec2::new(to.x, to.z));
        }
    }

    /// Va en `at` (vue d'au-dessus) : jamais plus bas que `LOWEST`, jamais devant `head`.
    fn place(&mut self, mut at: Vec2) {
        let len = at.length();
        if len > rim() {
            at *= rim() / len;
        }
        let ahead = at.dot(self.head);
        if ahead > 0.0 {
            if at.length() > PUSH_FROM {
                // Elle tourne autour de la bombe : le haut de l'écran tourne avec elle.
                let side = at.normalize();
                let head = self.head - side * self.head.dot(side);
                self.head = head.normalize_or(Vec2::new(-side.y, side.x));
            } else {
                at -= self.head * ahead;
            }
        }
        self.at = at;
    }

    /// À chaque image : un bloc plein entre la bombe et elle, elle se met devant, tout de
    /// suite ; sinon elle repart vers `DIST`.
    pub fn update(&mut self, world: &World, dt: f32) {
        let room = room(world, self.center, self.dir());
        self.dist = if room < self.dist {
            room
        } else {
            self.dist + (room - self.dist) * (dt * RELEASE).min(1.0)
        };
    }

    /// Place de la caméra, vue (matrice) et direction du regard.
    pub fn view(&self) -> (Vec3, Mat4, Vec3) {
        let (dir, up, _) = self.frame();
        let pos = self.center + dir * self.dist;
        (pos, Mat4::look_to_rh(pos, -dir, up), -dir)
    }

    /// Le haut de l'écran, à plat : la minimap tourne comme l'image.
    pub fn screen_up_flat(&self) -> Vec3 {
        let (_, up, _) = self.frame();
        Vec3::new(up.x, 0.0, up.z).normalize_or(Vec3::new(self.head.x, 0.0, self.head.y))
    }
}

/// Place libre de `from` vers `dir`, jusqu'à `DIST` : avant le premier bloc plein.
fn room(world: &World, from: Vec3, dir: Vec3) -> f32 {
    minelib_world::raycast::raycast_solid(world, from.into(), dir.into(), DIST)
        .map_or(DIST, |h| (h.distance - MARGIN).max(NEAREST))
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use minelib_world::{BlockId, ChunkPos};

    fn open_world() -> World {
        let mut w = World::new(0);
        for dz in -2..=2 {
            for dx in -2..=2 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        for z in -30..30 {
            for x in -30..30 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        w
    }

    /// La bombe, posée au sol (le dessus du sol est à y = 11), et le centre de la coupole.
    const BOMB: Vec3 = Vec3::new(0.5, 11.0, 0.5);
    const CENTER: Vec3 = Vec3::new(0.5, 11.4, 0.5);

    fn cam(yaw: f32) -> DeathCam {
        DeathCam::over_bomb(yaw, BOMB)
    }

    fn settle(c: &mut DeathCam, w: &World, s: f32) {
        for _ in 0..(s * 60.0) as usize {
            c.update(w, 1.0 / 60.0);
        }
    }

    fn flat(d: Vec3) -> Vec3 {
        Vec3::new(d.x, 0.0, d.z).normalize()
    }

    #[test]
    fn it_starts_right_above_the_bomb_looking_where_he_looked_and_rises() {
        let w = open_world();
        // Il regardait vers +x (lacet de 90°).
        let mut c = cam(std::f32::consts::FRAC_PI_2);
        let (pos, _, look) = c.view();
        assert!((pos - CENTER).length() < 0.5, "elle part de la bombe");
        assert!(look.dot(Vec3::NEG_Y) > 0.999, "elle regarde vers le bas");
        let (_, up, _) = c.frame();
        assert!(up.dot(Vec3::X) > 0.999, "le haut de l'écran : là où il regardait, {up}");
        assert!(c.screen_up_flat().dot(Vec3::X) > 0.999);
        settle(&mut c, &w, 1.0);
        let (pos, _, look) = c.view();
        assert!((pos - (CENTER + Vec3::Y * DIST)).length() < 0.05, "{pos}");
        assert!(look.dot(Vec3::NEG_Y) > 0.999, "juste au-dessus de la bombe");
        assert!(c.over(BOMB) && !c.over(BOMB + Vec3::X * 3.0));
    }

    #[test]
    fn the_mouse_takes_her_down_on_its_side() {
        // Il regardait vers -z : sa droite est +x.
        let down = |dx: f32, dy: f32| {
            let mut c = cam(0.0);
            c.turn(dx, dy);
            c.dir()
        };
        let right = down(0.4, 0.0);
        assert!(right.x > 0.36 && right.z.abs() < 1e-3, "{right}");
        let left = down(-0.4, 0.0);
        assert!(left.x < -0.36 && left.z.abs() < 1e-3, "{left}");
        // À peu près autant de chemin sur la coupole que de geste.
        assert!((right.angle_between(Vec3::Y) - 0.4).abs() < 0.03);
        // Souris vers le bas de l'écran : elle descend de ce côté-là (derrière), tout droit.
        let behind = down(0.0, 0.8);
        assert!(behind.z > 0.7 && behind.x.abs() < 1e-3, "{behind}");
        assert!((behind.angle_between(Vec3::Y) - 0.8).abs() < 1e-3);
        // Vers le haut : tout en haut, au-dessus de la bombe, elle ne va pas plus loin (de
        // l'autre côté, l'image se retournerait).
        let up = down(0.0, -0.6);
        assert!(up.y > 0.9999, "{up}");
        // Le geste inverse la ramène en haut.
        let mut c = cam(0.0);
        c.turn(0.3, 0.0);
        c.turn(-0.3, 0.0);
        assert!(c.dir().y > 0.999, "{}", c.dir());
        // Descendue derrière, elle remonte en poussant la souris vers le haut, et s'arrête
        // au-dessus de la bombe, l'image toujours dans le même sens.
        let mut c = cam(0.0);
        c.turn(0.0, 0.8);
        c.turn(0.0, -2.0);
        assert!(c.dir().y > 0.9999, "{}", c.dir());
        let (_, up, _) = c.frame();
        assert!(up.dot(Vec3::NEG_Z) > 0.999, "{up}");
    }

    #[test]
    fn lower_she_turns_around_the_bomb_but_never_below_ten_degrees() {
        let low = LOWEST.sin();
        let mut c = cam(0.0);
        // Souris vers le bas : elle descend derrière, jusqu'à 10° au-dessus de l'horizon.
        c.turn(0.0, 3.0);
        assert!((c.dir().y - low).abs() < 1e-3, "{}", c.dir());
        assert!(c.dir().z > 0.9, "derrière : {}", c.dir());
        // Vers la droite de l'écran : elle tourne autour de la bombe (vers la droite d'abord), à la
        // même hauteur, et en fait le tour.
        let first = {
            let mut d = c;
            d.turn(0.1, 0.0);
            d.dir()
        };
        assert!(first.x > 0.05, "{first}");
        let mut turned = 0.0;
        for _ in 0..100 {
            let before = flat(c.dir());
            c.turn(0.1, 0.0);
            assert!((c.dir().y - low).abs() < 1e-3);
            turned += before.angle_between(flat(c.dir()));
        }
        assert!(turned > 6.5, "{turned}");
        // Vers la gauche : dans l'autre sens.
        let before = flat(c.dir());
        c.turn(-0.5, 0.0);
        assert!(before.angle_between(flat(c.dir())) > 0.4);
        // Vers le haut de l'écran : elle remonte vers le haut de la coupole.
        c.turn(0.0, -0.6);
        assert!(c.dir().y > low + 0.35, "{}", c.dir());
        // Un très grand geste ne la fait pas sortir de la coupole.
        c.turn(-40.0, 25.0);
        c.turn(33.0, -17.0);
        assert!(c.dir().y >= low - 1e-3 && c.dir().is_normalized());
        assert!(c.at.dot(c.head) <= 1e-4 && c.head.is_normalized());
    }

    #[test]
    fn the_picture_keeps_its_way_on_top_and_is_level_lower_without_ever_jumping() {
        let mut c = cam(0.0);
        let (_, up, _) = c.frame();
        assert!(up.dot(Vec3::NEG_Z) > 0.999);
        // Descendue derrière : droite tout le long, le haut de l'écran là où il regardait.
        c.turn(0.0, 0.7);
        let (_, up, right) = c.frame();
        assert!(right.y.abs() < 1e-4 && up.dot(Vec3::NEG_Z) > 0.7, "{up} {right}");
        // En tournant depuis le haut, elle descend sur le côté, puis tourne autour de la bombe,
        // l'image de plus en plus droite.
        let mut c = cam(0.0);
        c.turn(2.0, 0.0);
        let (dir, up, right) = c.frame();
        let from_top = dir.angle_between(Vec3::Y);
        assert!(from_top > 0.6 && from_top < LEVEL_AT + 1e-3, "{dir}");
        assert!(flat(dir).dot(Vec3::X) < 0.9, "elle a tourné autour : {dir}");
        assert!(right.y.abs() < 0.1 && up.y > 0.0, "{up} {right}");
        // Plus bas que `LEVEL_AT` du haut : l'horizon tout à fait à plat.
        c.turn(0.0, 0.5);
        let (dir, up, right) = c.frame();
        assert!(dir.angle_between(Vec3::Y) > LEVEL_AT, "{dir}");
        assert!(right.y.abs() < 1e-4 && up.y > 0.0, "{up} {right}");
        // N'importe quels gestes : jamais de saut de l'image, ni la tête en bas.
        let mut c = cam(0.7);
        let (_, mut prev, _) = c.frame();
        for k in 0..3000 {
            let a = k as f32 * 0.731;
            let b = k as f32 * 0.137;
            c.turn(a.sin() * 0.04 + b.cos() * 0.02, a.cos() * 0.03 - b.sin() * 0.02);
            let (dir, up, right) = c.frame();
            assert!(up.angle_between(prev) < 0.25, "un saut de l'image en {k} : {dir}");
            assert!(up.y >= -1e-4, "la tête en bas en {k} : {dir} {up}");
            assert!(dir.y >= LOWEST.sin() - 1e-3 && (right.length() - 1.0).abs() < 1e-3);
            prev = up;
        }
    }

    #[test]
    fn she_never_goes_into_blocks_and_comes_back_slowly() {
        let mut w = open_world();
        // Un plafond au-dessus de la bombe (le bloc y = 15 : 3,6 blocs au-dessus du centre).
        for z in -3..=3 {
            for x in -3..=3 {
                w.set(x, 15, z, BlockId::STONE);
            }
        }
        let mut c = cam(0.0);
        settle(&mut c, &w, 1.0);
        let (pos, _, _) = c.view();
        assert!(pos.y < 15.0 - 0.2 && pos.y > CENTER.y, "sous le plafond : {pos}");
        let under = c.dist;
        // Descendue sur un côté, hors du plafond : elle repart, doucement.
        c.turn(0.0, 1.3);
        c.update(&w, 1.0 / 60.0);
        let near = c.dist;
        assert!(near > under && near < under + 1.0, "pas d'un coup : {under} → {near}");
        settle(&mut c, &w, 2.0);
        assert!(c.dist > DIST - 0.1, "{}", c.dist);
        // Un mur tout autour, à 4 blocs : elle se met devant, tout de suite.
        for y in 11..25 {
            for k in -4..=5 {
                w.set(5, y, k, BlockId::STONE);
                w.set(-4, y, k, BlockId::STONE);
                w.set(k, y, 5, BlockId::STONE);
                w.set(k, y, -4, BlockId::STONE);
            }
        }
        c.update(&w, 1.0 / 60.0);
        let (pos, _, _) = c.view();
        assert!((pos - CENTER).length() < 6.0, "{pos}");
        // Où que la souris l'emmène, la caméra n'est jamais dans un bloc plein.
        for k in 0..600 {
            let a = k as f32 * 0.37;
            c.turn(a.sin() * 0.2, a.cos() * 0.15);
            c.update(&w, 1.0 / 60.0);
            let (pos, _, _) = c.view();
            let b = pos.floor();
            assert!(
                !w.get(b.x as i32, b.y as i32, b.z as i32).is_solid(),
                "dans un bloc à {pos}"
            );
        }
    }
}
