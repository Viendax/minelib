// Minelib — (v216) éclairs : la foudre, l'arc tenu en main et ses étincelles sont des
// segments lumineux. Chaque segment est un rectangle tourné vers l'écran, large de son
// halo ; le pixel en tire un cœur blanc très fin et un halo bleuté qui s'éteint au bord.
// La lumière s'ajoute à l'image (rien n'est assombri), et les murs devant cachent l'éclair.

// Début des uniformes du monde.
struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    fog: vec4<f32>,
    sun: vec4<f32>,
    sel_min: vec4<f32>,
    sel_max: vec4<f32>,
    light: vec4<f32>,
    cur_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    // xy = taille de l'image (px)
    screen: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
// Avec l'anticrénelage, les éclairs sont dessinés après lui, sur l'image finale (nets dès
// la première image, sans traînée) : la profondeur du monde de l'image dit ce qui les
// cache.
@group(1) @binding(0) var scene_depth: texture_depth_2d;

struct Seg {
    // Extrémités : dans le monde (xyz) ou déjà à l'écran (clip space) selon `misc.w`.
    // (v217) Dans le monde, `a.w` dit ce qu'est le segment devant la couche de nuages :
    // 1 = un éclair (les nuages le cachent une fois qu'il y est entré), 2 = sa lueur dans
    // le nuage (large et douce, visible seulement là où il y a du nuage).
    @location(0) a: vec4<f32>,
    @location(1) b: vec4<f32>,
    // rgb = teinte du halo, a = force à l'extrémité a.
    @location(2) color: vec4<f32>,
    // x = force à l'extrémité b ; y, z = demi-largeur du halo en a et en b (blocs dans le
    // monde ; part de la hauteur de l'écran sinon) ; w = 1 : extrémités déjà à l'écran.
    @location(3) misc: vec4<f32>,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    // Position dans le repère du segment, en demi-largeurs du halo : x le long (0 en a),
    // y en travers (−1 … 1).
    @location(0) @interpolate(linear) at: vec2<f32>,
    @location(1) @interpolate(flat) color: vec3<f32>,
    // x = longueur du segment (en demi-largeurs), y et z = force en a et en b.
    @location(2) @interpolate(flat) seg: vec3<f32>,
    // Position à l'écran (−1 … 1), pour lire la profondeur du monde.
    @location(3) @interpolate(linear) ndc: vec2<f32>,
    // (v217) x, y = hauteur des extrémités a et b au-dessus de la caméra, sur la planète
    // des nuages (blocs) ; z = 0 : pas de nuages devant (segment à l'écran), 1 : éclair,
    // 2 : lueur dans le nuage.
    @location(4) @interpolate(flat) cloud: vec3<f32>,
    // (v373) Ampoule d'une lampe torche (`BOLT_BULB`) : la boule est une sphère dont on ne
    // voit que la calotte qui dépasse du verre. xyz = vers où pointe la lampe, dans le repère
    // du carré (à droite, en haut, vers l'œil) ; w = distance du centre au verre, en rayons.
    // w = −2 : une boule entière (rien n'est coupé).
    @location(5) @interpolate(flat) cap: vec4<f32>,
};

/// Plus près que ça de l'œil (w), un bout de segment est ramené devant.
const NEAR_W: f32 = 0.02;
/// (v235) Demi-largeur à l'écran (la demi-hauteur de l'écran vaut 1) que le halo d'un coup
/// de foudre ne dépasse pas, si près de l'œil qu'il passe.
/// (v244) 0,16 (0,075 avant) : le canal vu de près est plus large (`lightning::near_cap`).
const NEAR_R: f32 = 0.16;
/// Demi-largeur minimale à l'écran (px) : un éclair lointain reste un trait visible.
const MIN_PX: f32 = 1.3;
/// (v377) Demi-largeur à l'écran que le bout d'un faisceau (`BOLT_BEAM`) ne dépasse pas, tout
/// près de l'œil.
const BEAM_R: f32 = 2.0;
/// Le rectangle dépasse d'autant les deux bouts du segment (en demi-largeurs) : le halo
/// d'un bout de segment s'arrondit au-delà de lui.
const CAP: f32 = 1.0;
/// Rayon de la caméra sur la planète des nuages, à peu près (blocs ; il ne sert qu'à la
/// courbure de la couche au loin : voir `sky.rs`, `PLANET`).
const SHELL: f32 = 20300.0;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, s: Seg) -> VOut {
    return place(vi, s, g.view_proj);
}

// Après l'anticrénelage : sans son tremblement. (v268) Sans les boules de lumière (dessinées
// avant lui, voir `vs_ball`).
@vertex
fn vs_post(@builtin(vertex_index) vi: u32, s: Seg) -> VOut {
    if is_ball(s) {
        return hidden();
    }
    return place(vi, s, g.cur_view_proj);
}

/// (v268) « Le bloc vibre » : la boule de lumière d'une lumière dans un bloc de feuillage était
/// dessinée après l'anticrénelage, cachée par la profondeur du monde de cette image, prise avec
/// son décalage sous-pixel ; le bord du bloc devant elle et chaque trou du feuillage sautaient
/// d'un pixel d'une image à l'autre (aucune moyenne au fil des images pour eux). Les boules
/// sont maintenant ajoutées à l'image du monde avant l'anticrénelage, avec le même décalage,
/// cachées par la profondeur elle-même : leurs bords sont lissés et immobiles comme ceux des
/// blocs. Les autres segments (éclairs) restent après lui (nets dès la première image).
///
/// (v371) « Une ancienne mise à jour, je t'avais demandé d'améliorer le rendu de près ; ça fait
/// ce bug de loin, enlève ces changements » : de la v305 à la v370, la boule écrivait le
/// mouvement de son centre dans l'image du mouvement, là où elle dominait. Tout ce qu'il y avait
/// dans son disque (les rayons, le paysage derrière) était alors repris avec ce mouvement-là et
/// pas le sien : en passant vite, de loin, un disque net autour de la lumière, d'une autre
/// clarté que le reste. Retiré : la boule ne touche plus à l'image du mouvement ; elle dit
/// seulement sa part de lumière dans le pixel (`fs_ball`, `light_mark`), et c'est
/// l'anticrénelage qui ne garde pas l'image d'avant là où cette lumière compte, quand la
/// caméra se déplace (taa.wgsl, `light_share`).
@vertex
fn vs_ball(@builtin(vertex_index) vi: u32, s: Seg) -> VOut {
    if !is_ball(s) {
        return hidden();
    }
    return place(vi, s, g.view_proj);
}

/// (v268) Une boule de lumière (`BOLT_BALL`, dans le monde) ? (v373) Ou l'ampoule d'une lampe
/// (`BOLT_BULB`). (v377) Pas le faisceau d'une machine de soirée (`BOLT_BEAM`, 5).
fn is_ball(s: Seg) -> bool {
    return s.misc.w <= 0.5 && s.a.w > 2.5 && s.a.w < 4.5;
}

/// (v268) Rien à dessiner : hors de l'écran.
fn hidden() -> VOut {
    var o: VOut;
    o.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    o.at = vec2<f32>(0.0);
    o.color = vec3<f32>(0.0);
    o.seg = vec3<f32>(0.0);
    o.ndc = vec2<f32>(0.0);
    o.cloud = vec3<f32>(0.0);
    o.cap = vec4<f32>(0.0, 0.0, 0.0, -2.0);
    return o;
}

fn place(vi: u32, s: Seg, view_proj: mat4x4<f32>) -> VOut {
    var o: VOut;
    o.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    o.at = vec2<f32>(0.0);
    o.color = s.color.rgb;
    o.seg = vec3<f32>(0.0);
    o.ndc = vec2<f32>(0.0);
    o.cloud = vec3<f32>(0.0);
    o.cap = vec4<f32>(0.0, 0.0, 0.0, -2.0);
    let screen = s.misc.w > 0.5;
    // (v373) Ampoule d'une lampe torche : `b` n'est pas un bout de segment (voir `BOLT_BULB`).
    let bulb = !screen && s.a.w > 3.5 && s.a.w < 4.5;
    var a = s.a;
    var b = s.b;
    var wa = s.misc.y;
    var wb = s.misc.z;
    var ia = s.color.a;
    var ib = s.misc.x;
    if !screen {
        // (v254) Comptés depuis la caméra (matrices du jeu sans sa translation : loin du
        // centre du monde, les grandes coordonnées ne font plus trembler l'image).
        // (v373) Une ampoule : un carré autour de son centre, comme une boule.
        let end_b = select(s.b.xyz, s.a.xyz, bulb);
        a = view_proj * vec4<f32>(s.a.xyz - g.cam_pos.xyz, 1.0);
        b = view_proj * vec4<f32>(end_b - g.cam_pos.xyz, 1.0);
        // Hauteur sur la planète des nuages : la couche descend vers l'horizon.
        let va = s.a.xyz - g.cam_pos.xyz;
        let vb = end_b - g.cam_pos.xyz;
        o.cloud = vec3<f32>(
            va.y + dot(va.xz, va.xz) / (2.0 * SHELL),
            vb.y + dot(vb.xz, vb.xz) / (2.0 * SHELL),
            // (v251) 3 : boule de lumière (`BOLT_BALL`). (v377) 4 : faisceau d'une machine de
            // soirée (`BOLT_BEAM`).
            select(select(select(1.0, 2.0, s.a.w > 1.5), 3.0, s.a.w > 2.5), 4.0, s.a.w > 4.5),
        );
    }
    // Derrière l'œil : rien, ou le bout qui dépasse ramené devant.
    if a.w < NEAR_W && b.w < NEAR_W {
        return o;
    }
    if a.w < NEAR_W {
        let t = (NEAR_W - a.w) / (b.w - a.w);
        a = mix(a, b, t);
        wa = mix(wa, wb, t);
        ia = mix(ia, ib, t);
    } else if b.w < NEAR_W {
        let t = (NEAR_W - b.w) / (a.w - b.w);
        b = mix(b, a, t);
        wb = mix(wb, wa, t);
        ib = mix(ib, ia, t);
    }
    // Demi-largeur du halo à l'écran (la demi-hauteur de l'écran vaut 1). Dans le monde :
    // la taille d'un bloc à cette distance (2e ligne de la projection).
    let scale = length(vec3<f32>(view_proj[0][1], view_proj[1][1], view_proj[2][1]));
    var ra = wa * 2.0;
    var rb = wb * 2.0;
    if !screen {
        ra = wa * scale / a.w;
        rb = wb * scale / b.w;
        // (v235) Un coup de foudre tombé tout près : le canal passe à côté de l'œil, ou
        // au-dessus de lui. Un point loin de l'œil mais presque dans son plan (profondeur
        // presque nulle) prenait une largeur immense à l'écran, et un grand rectangle blanc
        // couvrait l'image dès qu'on regardait vers le sol. La largeur que le jeu donne à
        // ces morceaux compte la distance à l'œil, pas la profondeur : c'est ici, à
        // l'écran, qu'elle se borne. (Pas l'éclair tenu ni la lueur dans les nuages.)
        if s.a.w > 0.5 && s.a.w < 1.5 {
            ra = min(ra, NEAR_R);
            rb = min(rb, NEAR_R);
        }
    }
    let thin = MIN_PX * 2.0 / max(g.screen.y, 1.0);
    var r = max(0.5 * (ra + rb), thin);
    // (v377) Le faisceau d'une machine de soirée (`BOLT_BEAM`) passe souvent tout près de
    // l'œil : il garde à chaque bout sa largeur à cette distance (un trapèze, exact : la
    // largeur à l'écran d'un trait de largeur constante varie droit d'un bout à l'autre), au
    // lieu de la moyenne des deux (un bout près de l'œil élargissait tout le trait, jusqu'au
    // mur d'en face). Le long du trait, tout se compte à sa largeur la plus fine.
    let beam_kind = !screen && s.a.w > 4.5;
    if beam_kind {
        ra = clamp(ra, thin, BEAM_R);
        rb = clamp(rb, thin, BEAM_R);
        r = min(ra, rb);
    }
    // Le segment à l'écran, en pixels carrés (x multiplié par le rapport de l'écran).
    let aspect = g.screen.x / max(g.screen.y, 1.0);
    let k = vec2<f32>(aspect, 1.0);
    let pa = a.xy / a.w * k;
    let pb = b.xy / b.w * k;
    var d = pb - pa;
    let len = length(d);
    if len > 1e-6 {
        d = d / len;
    } else {
        d = vec2<f32>(1.0, 0.0);
    }
    let n = vec2<f32>(-d.y, d.x);
    // 6 sommets : deux triangles (a−, a+, b−) et (b−, a+, b+).
    let at_b = vi == 2u || vi == 3u || vi == 5u;
    let side = select(-1.0, 1.0, vi == 1u || vi == 4u || vi == 5u);
    let along = select(-CAP, len / r + CAP, at_b);
    let across = select(r, select(ra, rb, at_b), beam_kind);
    let p = (pa + d * (along * r) + n * (side * across)) / k;
    // (Déjà divisé par w : les valeurs varient droit à l'écran.)
    o.clip = vec4<f32>(p, select(a.z / a.w, b.z / b.w, at_b), 1.0);
    o.at = vec2<f32>(along, side);
    o.seg = vec3<f32>(len / r, ia, ib);
    o.ndc = p;
    if bulb {
        // (v373) La sphère de l'ampoule, dont le centre est dans la tête de la lampe : seule
        // se voit la calotte qui dépasse du verre (`bulb_cap`), donc de devant seulement. Le
        // carré est dessiné à la profondeur du point de la sphère le plus proche de l'œil
        // (son centre, dans la lampe, serait caché par le verre).
        let right = normalize(vec3<f32>(view_proj[0][0], view_proj[1][0], view_proj[2][0]));
        let up = normalize(vec3<f32>(view_proj[0][1], view_proj[1][1], view_proj[2][1]));
        let back = cross(right, up);
        let n = s.b.xyz;
        o.cap = vec4<f32>(dot(n, right), dot(n, up), dot(n, back), s.b.w);
        let front = view_proj * vec4<f32>(s.a.xyz + back * s.misc.y - g.cam_pos.xyz, 1.0);
        if front.w > NEAR_W {
            o.clip.z = front.z / front.w;
        }
    }
    return o;
}

/// Lumière reçue en (`x`, `y`) d'un trait lumineux tendu de 0 à `len` le long de x, dont la
/// lueur s'étale sur `s` autour de lui (tout en demi-largeurs du halo) : 1 sur le trait.
/// C'est la somme de ce qu'envoie chaque point du trait : deux segments bout à bout
/// donnent exactement la lumière d'un seul, sans trou ni surbrillance à la jointure, même
/// en angle.
fn line_light(x: f32, y: f32, len: f32, s: f32) -> f32 {
    let ends = 0.5 * (tanh(1.2 * (len - x) / s) + tanh(1.2 * x / s));
    return exp(-(y * y) / (s * s)) * ends;
}

/// Couleur du pixel : un cœur blanc, étroit et très vif, et un halo coloré large qui
/// s'éteint au bord.
fn glow(i: VOut) -> vec3<f32> {
    let x = i.at.x;
    let y = i.at.y;
    let len = i.seg.x;
    let force = mix(i.seg.y, i.seg.z, clamp(x / max(len, 1e-5), 0.0, 1.0));
    let core = line_light(x, y, len, 0.07);
    let near = line_light(x, y, len, 0.19);
    let halo = line_light(x, y, len, 0.47);
    let edge = (1.0 - y * y) * (1.0 - y * y);
    let c = vec3<f32>(1.0) * (core * 2.6 + near * 0.3) + i.color * (near * 0.55 + halo * 0.3);
    return c * edge * force;
}

/// (v377) Faisceau d'une machine de soirée (`BOLT_BEAM`) : un trait de lumière de sa couleur,
/// le cœur plus clair (pas le blanc d'un éclair), le bord qui s'éteint en douceur.
fn beam(i: VOut) -> vec3<f32> {
    let x = i.at.x;
    let y = i.at.y;
    let len = i.seg.x;
    let force = mix(i.seg.y, i.seg.z, clamp(x / max(len, 1e-5), 0.0, 1.0));
    let core = line_light(x, y, len, 0.2);
    let body = line_light(x, y, len, 0.55);
    let edge = (1.0 - y * y) * (1.0 - y * y);
    let c = mix(i.color, vec3<f32>(1.0), 0.5) * (core * 1.3) + i.color * (body * 0.7);
    return c * edge * force;
}

/// (v251) Boule de lumière au centre d'une lumière ponctuelle (`BOLT_BALL`) : ronde, tournée
/// vers l'œil, un cœur blanc très vif et un halo de la couleur de la lumière qui s'éteint au
/// bord. Elle n'éclaire rien : c'est l'éclat de la source.
fn ball(i: VOut) -> vec3<f32> {
    let d2 = dot(i.at, i.at);
    let edge = max(1.0 - d2, 0.0);
    let core = exp(-d2 / (0.16 * 0.16));
    let near = exp(-d2 / (0.38 * 0.38));
    let halo = exp(-d2 / (0.72 * 0.72));
    let c = vec3<f32>(1.0) * (core * 3.0 + near * 0.35) + i.color * (near * 1.1 + halo * 0.45);
    // (v258) Fondu des bords (`seg.z`, 0 … 1) : la lueur s'efface en dégradé du rayon
    // 1 − fondu jusqu'au bord ; plus il est haut, plus les bords sont transparents et plus la
    // boule paraît petite (à 1, le dégradé part du centre ; le cœur reste vif). Le carré de la
    // courbe en S : l'image est encodée en sRGB, une lueur faible s'y voit encore, la fin du
    // dégradé doit tendre doucement vers rien pour ne pas laisser de cercle.
    let fade = clamp(i.seg.z, 0.0, 1.0);
    let t = clamp((sqrt(d2) - (1.0 - fade)) / max(fade, 1e-4), 0.0, 1.0);
    let keep = 1.0 - t * t * (3.0 - 2.0 * t);
    return c * edge * edge * i.seg.y * keep * keep * bulb_cap(i, d2);
}

/// (v373) « On ne doit voir cette boule que de l'avant de la lampe : fais juste dépasser un
/// de ses bords vers l'avant, plus de sa moitié à l'intérieur de la lampe, non visible »
/// (Viendax, 28 novembre) : part du pixel de la boule qui se voit. Le pixel montre le point de
/// la sphère tourné vers l'œil (dans le repère du carré : `at`, et vers l'œil ce qu'il reste
/// du rayon) ; il ne se voit que s'il est devant le plan du verre (`cap` : la direction de la
/// lampe et la distance du centre au verre, en rayons). De derrière ou de côté : rien, ou un
/// mince croissant. 1 pour une boule entière.
fn bulb_cap(i: VOut, d2: f32) -> f32 {
    if i.cap.w < -1.5 {
        return 1.0;
    }
    let toward = sqrt(max(1.0 - d2, 0.0));
    let ahead = dot(vec3<f32>(i.at, toward), i.cap.xyz) - i.cap.w;
    return clamp(ahead / 0.08, 0.0, 1.0);
}

/// Direction du regard pour ce point de l'écran, tirée des lignes de la matrice `m` (ni
/// inversion de matrice ni soustraction de la position de la caméra : voir `sky_dir`,
/// world.wgsl).
fn pixel_dir(ndc: vec2<f32>, m: mat4x4<f32>) -> vec3<f32> {
    let rx = vec3<f32>(m[0][0], m[1][0], m[2][0]);
    let ry = vec3<f32>(m[0][1], m[1][1], m[2][1]);
    let rw = vec3<f32>(m[0][3], m[1][3], m[2][3]);
    let d = cross(rx - ndc.x * rw, ry - ndc.y * rw);
    return normalize(d * select(-1.0, 1.0, dot(rw, d) >= 0.0));
}

/// (v217) L'éclair devant ou dans la couche de nuages. Sous leur base, on le voit en
/// entier. Une fois entré dans la couche, les nuages de ce côté du ciel le cachent : il
/// reste visible par les trouées, et là où il y a du nuage c'est sa lueur, large et douce,
/// qui éclaire le nuage de l'intérieur.
fn bolt_light(i: VOut, m: mat4x4<f32>) -> vec3<f32> {
    let mode = i.cloud.z;
    if mode < 0.5 {
        return glow(i);
    }
    if mode > 3.5 {
        return beam(i);
    }
    if mode > 2.5 {
        return ball(i);
    }
    let k = clamp(i.at.x / max(i.seg.x, 1e-5), 0.0, 1.0);
    // Hauteur dans la couche : 0 à sa base … 1 à son sommet.
    let thick = max(sky.cloud_geo.w, 1.0);
    let base = sky.cloud_geo.y - 0.4 * thick;
    let h = (sky.cloud_geo.x + mix(i.cloud.x, i.cloud.y, k) - base) / thick;
    if mode < 1.5 {
        if h <= 0.0 {
            return glow(i);
        }
        let open = clouds(pixel_dir(i.ndc, m)).a;
        return glow(i) * mix(1.0, open, smoothstep(0.0, 0.3, h));
    }
    if h <= -0.06 {
        return vec3<f32>(0.0);
    }
    let cloudy = 1.0 - clouds(pixel_dir(i.ndc, m)).a;
    let y = i.at.y;
    let edge = (1.0 - y * y) * (1.0 - y * y);
    let force = mix(i.seg.y, i.seg.z, k);
    let soft = line_light(i.at.x, y, i.seg.x, 0.6);
    return (i.color * 0.8 + vec3<f32>(0.2)) * soft * edge * force * cloudy * smoothstep(-0.06, 0.2, h);
}

@fragment
fn fs_main(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(bolt_light(i, g.view_proj), 0.0);
}

/// (v268) Boules de lumière dans l'image du monde, avant l'anticrénelage (voir `vs_ball`).
/// (v371) L'alpha : la marque de la lumière sans profondeur (`light_mark`).
@fragment
fn fs_ball(i: VOut) -> @location(0) vec4<f32> {
    let c = ball(i);
    return vec4<f32>(c, light_mark(c));
}

/// (v371) Marque, dans l'alpha de l'image du monde, de la lumière ajoutée sans profondeur à elle
/// (une boule de lumière ; les rayons font de même, vl_composite.wgsl) : 1 + sa plus forte
/// composante. Le mélange garde la plus grande (`taa::LIGHT_LAYER`) : le monde écrit au plus 1,
/// une marque est toujours au-dessus. Lue par l'anticrénelage (taa.wgsl, `light_share`).
fn light_mark(c: vec3<f32>) -> f32 {
    return 1.0 + max(c.r, max(c.g, c.b));
}

/// Ce pixel de l'éclair est-il derrière le monde ? (Profondeur inversée : plus grand =
/// plus près ; un millième de marge, la profondeur lue a le tremblement de l'anticrénelage.)
fn behind_world(ndc: vec2<f32>, z: f32) -> bool {
    let dims = vec2<f32>(textureDimensions(scene_depth));
    let px = clamp((ndc * vec2<f32>(0.5, -0.5) + 0.5) * dims, vec2<f32>(0.0), dims - 1.0);
    return z < textureLoad(scene_depth, vec2<i32>(px), 0) * 0.999;
}

@fragment
fn fs_post(i: VOut) -> @location(0) vec4<f32> {
    if behind_world(i.ndc, i.clip.z) {
        discard;
    }
    return vec4<f32>(bolt_light(i, g.cur_view_proj), 0.0);
}
