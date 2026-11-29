// Minelib — (v172) les autres joueurs (foule, partie FPS, construction), dessinés comme le
// modèle du joueur local en F5 : les mêmes pixels du skin (cuits avec leur grain dans une
// image par skin), le même ombrage des faces et la lumière reçue là où ils sont, lumières
// dynamiques comprises (albédo et surface pour l'éclairage différé). Les images des skins
// sont en couleurs linéaires (demi-flottants). Un seul modèle (six
// pavés) envoyé une fois, et une instance par joueur : sa pose (pieds, regard, marche,
// accroupi) est appliquée ici, comme `player_model::parts` le fait pour le joueur local.
// Ajouté à la suite d'entity.wgsl (caméra, normale des faces, sorties de l'anticrénelage).

@group(1) @binding(0) var skins: texture_2d_array<f32>;
@group(1) @binding(1) var skin_sampler: sampler;

struct PlayerIn {
    // Sommet du modèle : position (pixels, repère de sa partie), coordonnées dans l'image
    // du skin, partie (0 jambe gauche, 1 jambe droite, 2 poitrine, 3 bras gauche, 4 bras
    // droit, 5 tête, 6 ventre) et normale de sa face (repère de la partie).
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) part: u32,
    @location(3) normal: vec3<f32>,
    // Instance : pieds, (lacet, tangage), (phase de la marche, ampleur, accroupi), lumière
    // reçue (0..2), couche du skin (bits 0..15) et objet tenu (bit 16 : bras droit levé).
    @location(4) feet: vec3<f32>,
    @location(5) look: vec2<f32>,
    @location(6) motion: vec3<f32>,
    /// (v187) Sa pose à l'image d'avant (anticrénelage temporel) : pieds, regard, marche.
    @location(10) prev_feet: vec3<f32>,
    @location(11) prev_look: vec2<f32>,
    @location(12) prev_motion: vec3<f32>,
    /// (v303) Le reste de son allure : (en l'air : 1 il monte … −1 il tombe, direction de
    /// son déplacement par rapport à son regard, course 0 … 1), et à l'image d'avant.
    @location(13) extra: vec3<f32>,
    @location(14) prev_extra: vec3<f32>,
    @location(7) light: vec3<f32>,
    @location(8) skin: u32,
    // Rectangle de la face dans l'image du skin (0..1 : u0, v0, u1, v1) : la lecture y
    // reste (sur les arêtes, l'interpolation déborde à peine sur la face voisine).
    @location(9) rect: vec4<f32>,
};

struct PlayerOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: i32,
    @location(2) world: vec3<f32>,
    @location(3) light: vec3<f32>,
    @location(4) shade: f32,
    @location(5) @interpolate(flat) rect: vec4<f32>,
    /// Le même point à l'image d'avant (le joueur a bougé entre les deux).
    @location(6) prev_world: vec3<f32>,
    /// (v254) Place depuis la caméra, exacte (normale de la face, vecteurs de mouvement).
    @location(7) rel: vec3<f32>,
    @location(8) prev_rel: vec3<f32>,
};

fn m_trans(t: vec3<f32>) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(t, 1.0),
    );
}

/// Tassement d'une jambe accroupie (voir `part_matrix`).
fn m_scale_y(k: f32) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, k, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

fn m_scale(s: f32) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(s, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, s, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, s, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

// Mêmes rotations que glam (`Mat4::from_rotation_x`, `from_rotation_y`).
fn m_rot_x(a: f32) -> mat4x4<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat4x4<f32>(
        vec4<f32>(1.0, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, c, s, 0.0),
        vec4<f32>(0.0, -s, c, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

fn m_rot_z(a: f32) -> mat4x4<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat4x4<f32>(
        vec4<f32>(c, s, 0.0, 0.0),
        vec4<f32>(-s, c, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

fn m_rot_y(a: f32) -> mat4x4<f32> {
    let c = cos(a);
    let s = sin(a);
    return mat4x4<f32>(
        vec4<f32>(c, 0.0, -s, 0.0),
        vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(s, 0.0, c, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

// (v225) Proportions d'un personnage de CS2 : mêmes valeurs que `player_model` (LEG, LEG_X,
// SHOULDER_Y, ARM_X, BODY_H, en pixels de 1,8/32 bloc).
// (v234) Tête agrandie de 7,5 % (4,8375 pixels), le reste du corps réduit d'autant pour
// garder 32 pixels de haut : les valeurs de la v225 fois 27,1625 / 27,5
// (`player_model::BODY_K`).
// (v264) Tête de 4 colonnes du skin du corps (3,6129 pixels), le corps agrandi pour garder
// 32 pixels : les valeurs de la v225 fois 32 / 31.
const LEG: f32 = 15.483871;
// (v256) Jambes écartées (trois colonnes du skin de large, 0,8 pixel entre elles).
const LEG_X: f32 = 1.754839;
// (v256) Épaule placée pour que le bras écarté de `ARM_SPLAY` (6°) ne touche la poitrine
// que par le coin du haut.
const SHOULDER_Y: f32 = 11.255033;
const ARM_X: f32 = 5.213308;
const ARM_SPLAY: f32 = 0.104720;
const BODY_H: f32 = 12.903226;
// (v260) Hauteur du ventre (le bas du corps : 5 rangées du skin sur 12) et demi-profondeur du
// corps : le dos se plie à la taille, autour du bord arrière du haut du ventre.
const BELLY_H: f32 = 5.376344;
const HALF_D: f32 = 1.806452;
// (v260) Accroupi : penche du ventre, pli du dos à la taille (la poitrine est penchée de leur
// somme) et tassement des hanches (pixels) ; `player_model::crouch_lean`. (v247) La tête
// accroupie reste dans la boîte de 1,5 bloc.
const CROUCH_BELLY_LEAN: f32 = 0.3248;
const CROUCH_BEND: f32 = 0.25;
const CROUCH_HIP_DROP: f32 = 4.837;
// (v225) Foudre de Zeus : le bras droit levé (radians), `player_model::ZEUS_RAISE`.
const ZEUS_RAISE: f32 = 1.15;
// (v239) Objet tenu en construction : le bras droit pointé plus bas que le regard (radians),
// `player_model::ITEM_AIM_DROP`.
const ITEM_AIM_DROP: f32 = 0.367;

// (v290) Genoux et coudes (`player_model::bends`, `lowers`) : épaisseur de la jambe, hauteur
// de la coupe du bras et demi-épaisseur du bras (pixels), plis du coude (repos, marche,
// accroupi) et du genou (marche, le plus fort), largeur du bas d'un membre plié.
const LEG_D: f32 = 3.612903;
const ARM_CUT: f32 = -4.129032;
const ARM_HALF: f32 = 1.419355;
const ELBOW_REST: f32 = 0.22;
const ELBOW_WALK: f32 = 0.45;
const ELBOW_CROUCH: f32 = 0.3;
const KNEE_WALK: f32 = 0.9;
const KNEE_MAX: f32 = 1.45;
const LOWER_NARROW: f32 = 0.98;

fn m_scale_x(k: f32) -> mat4x4<f32> {
    return mat4x4<f32>(
        vec4<f32>(k, 0.0, 0.0, 0.0),
        vec4<f32>(0.0, 1.0, 0.0, 0.0),
        vec4<f32>(0.0, 0.0, 1.0, 0.0),
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}

/// (v303) Les angles des membres dans une pose (`player_model::Gait`) : x gauche, y droite.
struct Gait {
    leg: vec2<f32>,
    leg_out: vec2<f32>,
    knee: vec2<f32>,
    arm: vec2<f32>,
    arm_out: vec2<f32>,
    elbow: vec2<f32>,
    held: f32,
    lift: f32,
    held_drop: f32,
};

const STRIDE: f32 = 0.75;
const STRIDE_RUN: f32 = 0.2;
const ARM_RUN: f32 = 0.15;
const ARM_BACK: f32 = 0.25;
const KNEE_RUN: f32 = 0.35;
const ELBOW_RUN: f32 = 1.0;
const SIDE_STEP: f32 = 0.3;
const ARM_LAG: f32 = 0.3;

/// (v303) `player_model::gait`, ligne pour ligne : la marche, la course, le pas de côté, le
/// saut. `m` : (moment du pas, ampleur, accroupi) ; `e` : (en l'air, direction, course).
fn gait(m: vec3<f32>, e: vec3<f32>) -> Gait {
    let s = clamp(m.y, 0.0, 1.0);
    let r = clamp(e.z, 0.0, 1.0);
    let up = clamp(e.x, 0.0, 1.0);
    let down = clamp(-e.x, 0.0, 1.0);
    let ground = 1.0 - max(up, down);
    let f = cos(e.y);
    let side = abs(sin(e.y));
    let sw = sin(m.x);
    let cw = cos(m.x);
    let swa = sin(m.x - ARM_LAG);
    let pace = s * ground;
    let lead = 0.5 + 0.5 * sw;
    // Jambe gauche : +1 ; droite : −1. Bras : l'inverse.
    let sgn = vec2<f32>(1.0, -1.0);
    let w = vec2<f32>(lead, 1.0 - lead);
    let apart = max(sw * sgn, vec2<f32>(0.0));
    var o: Gait;
    o.leg = (STRIDE + STRIDE_RUN * r) * pace * f * sw * sgn
        + up * mix(vec2<f32>(-0.3), vec2<f32>(0.85), w)
        + down * mix(vec2<f32>(-0.2), vec2<f32>(0.3), w);
    o.leg_out = SIDE_STEP * pace * side * apart + vec2<f32>(0.12 * down);
    o.knee = (KNEE_WALK + KNEE_RUN * r) * pace
        * (abs(f) * max(cw * sgn, vec2<f32>(0.0)) + 0.5 * side * apart)
        + up * mix(vec2<f32>(0.5), vec2<f32>(1.3), w)
        + down * mix(vec2<f32>(0.25), vec2<f32>(0.5), w);
    o.arm = -(STRIDE + ARM_RUN * r) * pace * f * swa * sgn - vec2<f32>(ARM_BACK * r * pace)
        + up * mix(vec2<f32>(0.55), vec2<f32>(0.9), w)
        - vec2<f32>(0.2 * down);
    // (v359) En tombant, l'écart grandit avec la chute (puissance 1,5 : moins à la fin d'un saut).
    o.arm_out = vec2<f32>(0.06 * side * pace + 0.25 * up + 0.75 * down * sqrt(down));
    o.elbow = vec2<f32>(ELBOW_REST + ELBOW_RUN * r * pace + 0.5 * up + 0.3 * down)
        + (ELBOW_WALK * (1.0 - r) + 0.25 * r) * pace * (vec2<f32>(0.5) - 0.5 * swa * sgn);
    o.held = 0.05 * pace * f * sw;
    o.lift = 0.03 * pace * sin(2.0 * m.x) + 0.15 * up - 0.1 * down;
    o.held_drop = 0.22 * r * pace;
    return o;
}

/// (v290) Angle dont la cuisse part en avant quand les hanches descendent de `drop` pixels
/// (`player_model::squat`) : le genou plie du double, le pied reste sous la hanche, au sol.
fn squat(drop: f32) -> f32 {
    let reach = sqrt(LEG * LEG + LEG_D * LEG_D / 4.0);
    return acos(clamp((LEG - drop) / reach, -1.0, 1.0)) - atan2(LEG_D / 2.0, LEG);
}

/// Repère (pixels → monde) d'un pavé du modèle dans la pose de l'instance. (v290) Onze
/// pavés : les sept de `player_model::parts` (les membres : leur moitié du haut), puis les
/// moitiés du bas (7, 8 : jambes gauche et droite ; 9, 10 : bras gauche et droit), tournées
/// du pli du genou ou du coude autour de leur charnière (`player_model::lowers`).
fn part_matrix(part: u32, v: PlayerIn) -> mat4x4<f32> {
    let ga = gait(v.motion, v.extra);
    if part < 7u {
        return limb_matrix(part, v, ga);
    }
    let crouch = clamp(v.motion.z, 0.0, 1.0);
    if part < 9u {
        var bend = ga.knee.x;
        if part == 8u {
            bend = ga.knee.y;
        }
        let knee = min(2.0 * squat(CROUCH_HIP_DROP * crouch) + bend, KNEE_MAX);
        var narrow = LOWER_NARROW;
        if knee == 0.0 {
            narrow = 1.0;
        }
        return limb_matrix(part - 7u, v, ga) * m_trans(vec3<f32>(0.0, -LEG / 2.0, -LEG_D / 2.0))
            * m_rot_x(-knee) * m_trans(vec3<f32>(0.0, LEG / 2.0, LEG_D / 2.0))
            * m_scale_x(narrow);
    }
    // Un bras tendu vers le regard (bit 17 ; le droit : tout objet tenu, bits 16 à 20) reste
    // droit.
    var straight = (v.skin & 0x20000u) != 0u;
    var fold = ga.elbow.x;
    if part == 10u {
        straight = (v.skin & 0x1f0000u) != 0u;
        fold = ga.elbow.y;
    }
    var elbow = 0.0;
    var narrow = 1.0;
    if !straight {
        elbow = fold + ELBOW_CROUCH * crouch;
        narrow = LOWER_NARROW;
    }
    return limb_matrix(part - 6u, v, ga) * m_trans(vec3<f32>(0.0, ARM_CUT, ARM_HALF))
        * m_rot_x(elbow) * m_trans(vec3<f32>(0.0, -ARM_CUT, -ARM_HALF)) * m_scale_x(narrow);
}

/// Repère des sept pavés de `player_model::parts`.
fn limb_matrix(part: u32, v: PlayerIn, ga: Gait) -> mat4x4<f32> {
    let px = 1.8 / 32.0;
    let base = m_trans(v.feet) * m_rot_y(-v.look.x) * m_scale(px);
    let crouch = clamp(v.motion.z, 0.0, 1.0);
    // (v260) « Plie légèrement le dos quand on sneak » : le ventre penche de `belly` autour
    // des hanches, la poitrine (avec les bras et la tête) de `lean`, un peu plus.
    let belly = CROUCH_BELLY_LEAN * crouch;
    let bend = CROUCH_BEND * crouch;
    let lean = belly + bend;
    let drop = CROUCH_HIP_DROP * crouch;
    let pitch = clamp(v.look.y, -1.4, 1.4);
    // (v290) Accroupi, la jambe ne se tasse plus : la cuisse part en avant de `squat`, le
    // genou plie du double (pavés 7 et 8).
    let thigh = squat(drop);
    if part == 0u {
        return base * m_trans(vec3<f32>(-LEG_X, LEG - drop, 0.0)) * m_rot_z(-ga.leg_out.x)
            * m_rot_x(ga.leg.x + thigh);
    }
    if part == 1u {
        return base * m_trans(vec3<f32>(LEG_X, LEG - drop, 0.0)) * m_rot_z(ga.leg_out.y)
            * m_rot_x(ga.leg.y + thigh);
    }
    // (v260) Ventre (6) : sous la poitrine, penché autour des hanches.
    if part == 6u {
        return base * m_trans(vec3<f32>(0.0, LEG - drop, 0.0)) * m_rot_x(-belly);
    }
    // Poitrine (2) : pliée de `bend` autour du bord arrière de la taille. Son repère est celui
    // du ventre, tourné de `bend` autour de sa hanche et décalé de p − R(bend)·p, où p est ce
    // bord (`player_model::Crouch::chest_at`). Debout : le repère du ventre.
    let sb = sin(bend);
    let cb = cos(bend);
    let dy = BELLY_H * (1.0 - cb) - HALF_D * sb;
    let dz = BELLY_H * sb + HALF_D * (1.0 - cb);
    let sa = sin(belly);
    let ca = cos(belly);
    let chest_at = vec3<f32>(0.0, LEG - drop + dy * ca + dz * sa, -dy * sa + dz * ca);
    let upper = base * m_trans(chest_at) * m_rot_x(-lean);
    if part == 2u {
        return upper;
    }
    // (v177) Arme à feu (bit 17) : les deux bras tendus vers le regard, un peu tournés
    // vers l'arme (`AIM_TURN_RIGHT`, `AIM_TURN_LEFT` de player_model.rs).
    // (v215) Lampe torche (bit 18) : le bras droit seul, tendu de même. (v239) Objet tenu en
    // construction (bits 18 et 20) : tendu de même, pointé plus bas (`ITEM_AIM_DROP`).
    if ((part == 3u || part == 4u) && (v.skin & 0x20000u) != 0u)
        || (part == 4u && (v.skin & 0x40000u) != 0u) {
        var side = -ARM_X;
        var turn = -0.5;
        var sign = -1.0;
        var down = 0.0;
        if part == 4u {
            side = ARM_X;
            turn = 0.15;
            sign = 1.0;
            if (v.skin & 0x100000u) != 0u {
                down = ITEM_AIM_DROP;
            }
        }
        // (v303) En visant avec une arme (bit 17), le bras ne baisse pas en courant.
        var run_drop = ga.held_drop;
        if (v.skin & 0x20000u) != 0u {
            run_drop = 0.0;
        }
        return upper * m_trans(vec3<f32>(side, SHOULDER_Y, 0.0)) * m_rot_y(turn)
            * m_rot_x(1.5707964 + max(pitch - down, -1.4) + lean + ga.held * sign + ga.lift
                - run_drop);
    }
    // (v256) Le bras qui pend est écarté du corps (`ARM_SPLAY`) ; pas celui qui tient un
    // objet (bit 16).
    if part == 3u {
        return upper * m_trans(vec3<f32>(-ARM_X, SHOULDER_Y, 0.0))
            * m_rot_z(-(ARM_SPLAY + ga.arm_out.x)) * m_rot_x(ga.arm.x + lean * 0.6);
    }
    if part == 4u {
        var raise = 0.0;
        // (v225) Foudre de Zeus (bit 19) : le bras levé devant soi, quel que soit le regard
        // (`player_model::parts`).
        if (v.skin & 0x80000u) != 0u {
            raise = ZEUS_RAISE;
        } else if (v.skin & 0x10000u) != 0u {
            raise = clamp(0.65 + 0.6 * pitch, 0.0, 2.0);
        }
        // (v303) Le bras levé : son léger balancement, baissé un peu en courant ; le bras
        // qui pend : son pas, écarté en tombant.
        var swung = ga.arm.y;
        var apart = ga.arm_out.y;
        if raise != 0.0 {
            swung = ga.held + ga.lift - 0.5 * ga.held_drop;
            apart = 0.0;
        }
        var splay = ARM_SPLAY;
        if (v.skin & 0x10000u) != 0u {
            splay = 0.0;
        }
        return upper * m_trans(vec3<f32>(ARM_X, SHOULDER_Y, 0.0)) * m_rot_z(splay + apart)
            * m_rot_x(swung + lean * 0.6 + raise);
    }
    // (v234) Tête posée au milieu du haut du corps (le cou), même penché : elle avance avec
    // lui (`player_model::neck`).
    let neck = chest_at + vec3<f32>(0.0, BODY_H * cos(lean), -BODY_H * sin(lean));
    return base * m_trans(neck) * m_rot_x(pitch);
}

/// (v200) Portée des reflets dans l'eau (blocs, à l'horizontale, `water_mirror::RANGE`) : les
/// blocs plus loin n'y sont pas, ils ne cacheraient pas un joueur derrière eux.
const WATER_MIRROR_RANGE: f32 = 64.0;

/// (v202) Le joueur (pieds en `feet`) est-il tout entier hors de l'image de cette passe ?
/// Test prudent sur une sphère autour de son corps, en coordonnées de découpe : déplacer un
/// point de `r` dans le monde change x, y et w d'au plus `r` fois la longueur de leur ligne
/// de la matrice. Dans une foule, la plupart sont derrière ou à côté de la caméra : leurs
/// 216 sommets n'ont plus à calculer deux poses chacun.
fn player_off_view(feet: vec3<f32>) -> bool {
    let m = g.view_proj;
    let c = m * vec4<f32>(feet + vec3<f32>(0.0, 0.9, 0.0) - g.cam_pos.xyz, 1.0);
    let r = 1.8;
    let lx = length(vec3<f32>(m[0][0], m[1][0], m[2][0]));
    let ly = length(vec3<f32>(m[0][1], m[1][1], m[2][1]));
    let lw = length(vec3<f32>(m[0][3], m[1][3], m[2][3]));
    let ex = r * (lx + lw);
    let ey = r * (ly + lw);
    return c.w + r * lw < 0.0 || c.x + c.w < -ex || c.x - c.w > ex || c.y + c.w < -ey
        || c.y - c.w > ey;
}

@vertex
fn vs_player(v: PlayerIn) -> PlayerOut {
    // (v200) Image des reflets dans l'eau (sa coupe au plan est multipliée par 1 000, celle
    // d'un miroir a une normale unitaire, voir water_mirror.rs) : seulement les joueurs à
    // portée, les autres hors de l'image. (v202) Et dans toute passe, ceux qui sont hors de
    // son image.
    // (v387) Dans l'image d'un métal, seulement ceux qui en sont à portée (`METAL_REACH`,
    // plus la taille d'un joueur).
    if (g.clip.y > 500.0 && distance(v.feet.xz, g.cam_pos.xz) > WATER_MIRROR_RANGE)
        || (metal_image() && distance(v.feet, g.cam_pos.xyz) > METAL_REACH + 2.5)
        || player_off_view(v.feet) {
        var out: PlayerOut;
        out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
        return out;
    }
    // (v254) Le modèle est posé depuis la caméra (ses pieds moins la caméra : deux grands
    // nombres voisins, exact), puis compté comme tel : loin du centre du monde, ses sommets
    // ne tremblent plus les uns par rapport aux autres. Sa place dans le monde en est tirée.
    let cam = g.cam_pos.xyz;
    var vr = v;
    vr.feet = v.feet - cam;
    let xf = part_matrix(v.part, vr);
    let rel = (xf * vec4<f32>(v.pos, 1.0)).xyz;
    let world = rel + cam;
    let n = normalize((xf * vec4<f32>(v.normal, 0.0)).xyz);
    var o: PlayerOut;
    o.clip = g.view_proj * vec4<f32>(rel, 1.0);
    // (v187) Où ce point était à l'image d'avant : la même partie du corps, dans la pose
    // de l'image d'avant (déplacement, demi-tour et balancement des membres compris).
    var p = v;
    p.feet = v.prev_feet - cam;
    p.look = v.prev_look;
    p.motion = v.prev_motion;
    p.extra = v.prev_extra;
    o.prev_rel = (part_matrix(v.part, p) * vec4<f32>(v.pos, 1.0)).xyz;
    o.prev_world = o.prev_rel + cam;
    o.rel = rel;
    o.uv = v.uv;
    o.layer = i32(v.skin & 0xffffu);
    o.world = world;
    o.light = v.light;
    // Centres des pixels du bord de la face (64 pixels de côté).
    o.rect = v.rect + vec4<f32>(0.5, 0.5, -0.5, -0.5) / 64.0;
    // `player_model::face_shade`.
    o.shade = clamp(0.78 + 0.22 * n.y + 0.06 * n.x, 0.45, 1.0);
    return o;
}

/// Couleur du pixel sans l'éclairage du lieu : le skin cuit, ombré selon la face.
fn player_albedo(i: PlayerOut) -> vec3<f32> {
    let uv = clamp(i.uv, i.rect.xy, i.rect.zw);
    return textureSampleLevel(skins, skin_sampler, uv, i.layer, 0.0).rgb * i.shade;
}

@fragment
fn fs_player(i: PlayerOut) -> @location(0) vec4<f32> {
    // (v190) Dans un miroir : rien de ce qui est derrière lui.
    // (v198) Moins d'un bloc derrière : un joueur collé au miroir, gardé entier.
    // (v387) Dans l'image d'un métal, la part qui s'y voit (a, couleur multipliée par a).
    let keep = metal_keep(i.world, i.rel);
    if dot(g.clip.xyz, i.world) + g.clip.w < -MIRROR_SLACK || keep <= 0.0 {
        discard;
    }
    // (v215) Dans le brouillard comme les blocs (`entity_fog`).
    let c = fogged(player_albedo(i) * i.light, i.world, entity_fog(i.world));
    return vec4<f32>(c * keep, keep);
}

// Avec l'anticrénelage : comme les entités fixes dans le monde (`fs_taa_world`).
@fragment
fn fs_player_taa(i: PlayerOut) -> TaaOut {
    let n = face_normal(i.rel);
    let cur = g.cur_view_proj * vec4<f32>(i.rel, 1.0);
    // (v187) Depuis où il était à l'image d'avant, et pas depuis le même point du monde :
    // sinon un joueur qui marche devant une caméra immobile n'aurait aucun mouvement, et
    // l'anticrénelage le ferait traîner.
    let prev = g.prev_view_proj * vec4<f32>(i.prev_rel, 1.0);
    let d = prev.xy / prev.w - cur.xy / cur.w;
    let base = player_albedo(i);
    // (v215) Dans le brouillard comme les blocs, lumières dynamiques comprises.
    let fog = entity_fog(i.world);
    var o: TaaOut;
    o.color = vec4<f32>(fogged(base * i.light, i.world, fog), 1.0);
    o.motion = d * vec2<f32>(0.5, -0.5) * g.screen.xy;
    o.albedo = vec4<f32>(base, 1.0);
    o.surf = vec4<f32>(gb_oct_encode(n), 1.0 - fog, gb_pack_spec(0.5 * (1.0 - fog), false));
    return o;
}

// ---------------------------------------------------------------- (v220) ombres des lumières
// Les joueurs dans l'atlas des ombres des joueurs (voir `EntAtlas` dans lights.rs) : une case
// par projecteur, six par lumière ponctuelle, mêmes places et même repère que l'atlas des
// blocs. Ce qui y est écrit : la distance à la lumière, rapportée à sa portée (comme les
// cartes des blocs, shadow_bake.wgsl).

struct LightJob {
    // xyz = position de la lumière, w = portée.
    pos_range: vec4<f32>,
    // Repère de la case : droite, haut, avant (w = tangente du demi-angle ; 1 pour une face
    // de cube).
    right: vec4<f32>,
    up: vec4<f32>,
    fwd: vec4<f32>,
};

// (Liaison 24 : après celles du ciel, 16 à 21, et des cartes d'ombre, 22 et 23.)
@group(0) @binding(24) var<uniform> lj: LightJob;

struct LjOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
};

@vertex
fn vs_player_light(v: PlayerIn) -> LjOut {
    let xf = part_matrix(v.part, v);
    let world = (xf * vec4<f32>(v.pos, 1.0)).xyz;
    let to = world - lj.pos_range.xyz;
    let c = vec3<f32>(dot(lj.right.xyz, to), dot(lj.up.xyz, to), dot(lj.fwd.xyz, to));
    let t = max(lj.fwd.w, 1e-4);
    var o: LjOut;
    // Même projection que `dl_shadow_uv` : (x, y) / (z · tan). La profondeur vient du
    // fragment (distance) : ici, seulement de quoi ne jamais couper devant ni derrière.
    o.clip = vec4<f32>(c.x / t, c.y / t, c.z * 0.5, c.z);
    o.world = world;
    return o;
}

@fragment
fn fs_player_light(i: LjOut) -> @builtin(frag_depth) f32 {
    let d = distance(i.world, lj.pos_range.xyz);
    // Collé à la lumière (la main qui tient une lampe) : pas d'ombre.
    if d < 0.3 {
        discard;
    }
    return clamp(d / max(lj.pos_range.w, 1e-3), 0.0, 1.0);
}
