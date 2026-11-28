// Minelib — (v372) explosions : grenade explosive, éclat de la flash, bombe.
// « Fais une explosion réaliste pour la grenade du FPS. » Une vraie grenade ne fait pas une
// boule de feu de cinéma : un éclair blanc d'un dixième de seconde, une boule de gaz brûlants
// qui gonfle d'un coup puis refroidit en un quart de seconde (blanc, jaune, orange, rouge
// sombre), et il reste sa fumée noire de suie qui monte, grisonne et se défait en trois
// secondes, avec la poussière soulevée au ras du sol autour du point d'impact et l'onde de
// choc qui file.
// Comme les flammes du molotov (flame.wgsl) : un vrai volume, une boîte par explosion que le
// regard traverse pas à pas dans un champ posé dans le monde (le volume de bruit des
// nuages). On tourne autour, on est dedans, les murs la cachent.

// Début des uniformes du monde.
struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // xyz = caméra, w = temps (s)
    cam_pos: vec4<f32>,
    fog: vec4<f32>,
    sun: vec4<f32>,
    sel_min: vec4<f32>,
    sel_max: vec4<f32>,
    light: vec4<f32>,
    cur_view_proj: mat4x4<f32>,
    prev_view_proj: mat4x4<f32>,
    screen: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(1) @binding(0) var noise: texture_3d<f32>;
@group(1) @binding(1) var noise_s: sampler;
// Avec l'anticrénelage, les explosions sont dessinées après lui, sur l'image finale : la
// profondeur du monde de l'image dit ce qui les cache.
@group(2) @binding(0) var scene_depth: texture_depth_2d;

struct Blast {
    // xyz = centre de l'explosion (monde) ; w = taille (1 : une grenade)
    @location(0) at: vec4<f32>,
    // x = âge (s), y = graine, z = sorte (0 grenade, 1 flash, 2 bombe), w = distance du sol
    // sous le centre (blocs ; négatif : pas de sol, pas de poussière)
    @location(1) misc: vec4<f32>,
};

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) at: vec4<f32>,
    @location(2) @interpolate(flat) misc: vec4<f32>,
    // Position à l'écran (−1 … 1), pour lire la profondeur du monde.
    @location(3) @interpolate(linear) ndc: vec2<f32>,
};

/// Demi-largeur de la boîte, et ce qu'elle a sous et au-dessus du centre (× la taille).
const HALF: f32 = 4.4;
const DOWN: f32 = 1.3;
const UP: f32 = 5.6;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, b: Blast) -> VOut {
    return place(vi, b, g.view_proj);
}

// Après l'anticrénelage : sans son tremblement.
@vertex
fn vs_post(@builtin(vertex_index) vi: u32, b: Blast) -> VOut {
    return place(vi, b, g.cur_view_proj);
}

/// Boîte de l'explosion : 6 faces de 2 triangles, tournées vers l'extérieur.
fn place(vi: u32, b: Blast, view_proj: mat4x4<f32>) -> VOut {
    let face = vi / 6u;
    let k = array<u32, 6>(0u, 1u, 2u, 0u, 2u, 3u)[vi % 6u];
    let sg = select(-1.0, 1.0, face % 2u == 0u);
    var n = vec3<f32>(0.0);
    var u = vec3<f32>(0.0);
    var v = vec3<f32>(0.0);
    if face < 2u {
        n = vec3<f32>(sg, 0.0, 0.0);
        u = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 1.0, 0.0), sg > 0.0);
        v = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), sg > 0.0);
    } else if face < 4u {
        n = vec3<f32>(0.0, sg, 0.0);
        u = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), sg > 0.0);
        v = select(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0, 0.0, 0.0), sg > 0.0);
    } else {
        n = vec3<f32>(0.0, 0.0, sg);
        u = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), sg > 0.0);
        v = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), sg > 0.0);
    }
    let c = array<vec2<f32>, 4>(vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0))[k];
    let unit = 0.5 + 0.5 * (n + c.x * u + c.y * v);
    let s = b.at.w;
    let lo = b.at.xyz - vec3<f32>(HALF, DOWN, HALF) * s;
    let size = vec3<f32>(2.0 * HALF, DOWN + UP, 2.0 * HALF) * s;
    var o: VOut;
    o.world = lo + unit * size;
    // Compté depuis la caméra (matrices du jeu sans sa translation).
    o.clip = view_proj * vec4<f32>(o.world - g.cam_pos.xyz, 1.0);
    o.at = b.at;
    o.misc = b.misc;
    o.ndc = o.clip.xy / max(o.clip.w, 1e-4);
    return o;
}

/// Tirage par pixel : le départ des pas est décalé d'un pixel à l'autre (pas de bandes).
fn dither(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
}

/// Couleur d'un gaz qui brûle selon sa chaleur (0 éteint … 1 et plus : à blanc) : rouge
/// sombre, orange, jaune, blanc.
fn glow(t: f32) -> vec3<f32> {
    var c = mix(vec3<f32>(0.42, 0.04, 0.0), vec3<f32>(1.0, 0.32, 0.04) * 2.6, smoothstep(0.05, 0.36, t));
    c = mix(c, vec3<f32>(1.0, 0.72, 0.3) * 6.0, smoothstep(0.3, 0.7, t));
    c = mix(c, vec3<f32>(1.0, 0.95, 0.86) * 12.0, smoothstep(0.68, 1.1, t));
    return c * smoothstep(0.015, 0.09, t);
}

/// Ce qu'il y a au point `p` (monde). rgb = lumière émise par bloc traversé (le feu), a = ce
/// qui cache par bloc traversé (fumée, poussière) ; `tint` : couleur de ce qui cache, à la
/// lumière du lieu.
struct Field {
    emit: vec3<f32>,
    sigma: f32,
    tint: vec3<f32>,
};

fn field(p: vec3<f32>, b_at: vec4<f32>, misc: vec4<f32>, amb: f32, sun: vec3<f32>) -> Field {
    let s = b_at.w;
    let kind = misc.z;
    let flash = kind > 0.5 && kind < 1.5;
    // Une grosse explosion évolue plus lentement.
    let tau = misc.x / mix(1.0, s, 0.6);
    let seed = misc.y;
    // La fumée et la poussière s'en vont à la fin de l'effet (mêmes durées que
    // `equip::BlastKind::life`).
    let life = select(3.4, 5.0, kind > 1.5);
    let gone = 1.0 - smoothstep(0.5 * life, life, misc.x);
    var f: Field;
    f.emit = vec3<f32>(0.0);
    f.sigma = 0.0;
    f.tint = vec3<f32>(0.0);
    // Le nuage monte (l'air chaud), vite d'abord.
    let lift = 0.5 * tau + 0.55 * (1.0 - exp(-tau * 1.3));
    let q = (p - b_at.xyz) / s - vec3<f32>(0.0, lift, 0.0);
    // Rayon : il gonfle d'un coup (6 centièmes de seconde), puis s'étale doucement.
    let rad = 1.7 * (1.0 - exp(-tau / 0.06)) + 0.3 * tau + 0.02;
    let r = length(q) / rad;
    if r < 1.7 {
        // Le bruit gonfle avec la boule (ses volutes s'écartent du centre), et tourne
        // lentement sur lui-même en montant.
        let k = 0.5 + 0.5 * rad;
        let w = q / k;
        let o1 = vec3<f32>(seed * 0.37, seed * 0.11 - tau * 0.07, seed * 0.53);
        let n1 = textureSampleLevel(noise, noise_s, w * 0.19 + o1, 0.0);
        let n2 = textureSampleLevel(noise, noise_s, w * 0.47 + o1.zxy + vec3<f32>(0.0, -tau * 0.13, 0.0), 0.0);
        // Volutes : de plus en plus creusées quand la boule se défait.
        let amp = mix(0.3, 1.05, smoothstep(0.0, 1.6, tau));
        let d = 1.0 - r + (n1.r - 0.55) * amp + (n2.b - 0.5) * 0.3;
        let rho = smoothstep(0.0, 0.3, d);
        if rho > 0.001 {
            // Un gaz qui brûle est presque transparent : on voit son cœur à travers lui. La
            // suie vient quand il refroidit (un dixième de seconde), puis la fumée s'éclaircit
            // en s'étalant.
            var thick = smoothstep(0.02, 0.17, tau) * mix(8.5, 1.1, smoothstep(0.12, 1.3, tau)) * gone;
            // Chaleur : à blanc au départ, refroidie en un quart de seconde ; le cœur reste
            // chaud plus longtemps que le bord, et le bruit y découpe des veines.
            var heat = exp(-tau / 0.1) * (0.72 + 0.9 * clamp(d, 0.0, 1.0)) * (0.72 + 0.56 * n2.a);
            if flash {
                // La flash : un éclat blanc, presque pas de feu, une bouffée claire.
                heat = exp(-tau / 0.035) * 1.2;
                thick = 2.2 * (1.0 - smoothstep(0.1, 0.42, tau));
            }
            f.emit = glow(heat) * rho * 2.2;
            f.sigma = rho * thick;
            // Suie noire d'abord, qui grisonne ; éclairée par le jour (plus claire du côté du
            // soleil) et, tant qu'il brûle, par son propre feu.
            let soot = mix(vec3<f32>(0.035, 0.032, 0.03), vec3<f32>(0.3, 0.29, 0.275), smoothstep(0.25, 2.6, tau));
            let pale = vec3<f32>(0.62, 0.62, 0.6);
            let base = select(soot, pale, flash);
            let side = 0.62 + 0.38 * dot(normalize(q + vec3<f32>(0.0, 1e-3, 0.0)), sun);
            f.tint = base * (amb * side) + vec3<f32>(1.0, 0.42, 0.1) * (0.5 * exp(-tau / 0.16) * (1.0 - r * 0.5));
        }
    }
    // Poussière soulevée au ras du sol : un anneau qui s'écarte du point d'impact, s'élève un
    // peu et retombe.
    let ground = misc.w;
    if ground >= 0.0 && !flash {
        let y = (p.y - (b_at.y - ground)) / s;
        let high = 0.3 + 0.55 * tau;
        if y > -0.05 && y < high {
            let ring = 2.7 * (1.0 - exp(-tau / 0.2));
            let wide = 0.4 + 0.35 * tau;
            let a = (length(p.xz - b_at.xz) / s - ring) / wide;
            let band = exp(-a * a * 1.6) + 0.3 * (1.0 - smoothstep(0.0, ring, length(p.xz - b_at.xz) / s));
            let n = textureSampleLevel(noise, noise_s, vec3<f32>(p.x * 0.23 + seed, y * 0.4 - tau * 0.1, p.z * 0.23 - seed), 0.0).g;
            let up = smoothstep(-0.05, 0.08, y) * (1.0 - smoothstep(0.35 * high, high, y));
            let rho = band * up * (0.2 + 1.0 * n) * exp(-tau / 0.55) * smoothstep(0.0, 0.05, tau) * gone;
            if rho > 0.002 {
                let dust = vec3<f32>(0.46, 0.41, 0.35) * amb;
                let sg = rho * 1.3;
                f.tint = (f.tint * f.sigma + dust * sg) / max(f.sigma + sg, 1e-5);
                f.sigma += sg;
            }
        }
    }
    return f;
}

/// L'explosion le long du regard : rgb = sa lumière et sa fumée éclairée, a = ce qu'elle
/// cache de ce qui est derrière. `depth` : profondeur du monde à ce pixel (0 : rien ne le
/// cache).
fn blast(i: VOut, view_proj: mat4x4<f32>, depth: f32) -> vec4<f32> {
    let o = g.cam_pos.xyz;
    let d = normalize(i.world - o);
    let s = i.at.w;
    let kind = i.misc.z;
    let flash = kind > 0.5 && kind < 1.5;
    let tau = i.misc.x / mix(1.0, s, 0.6);
    let lo = i.at.xyz - vec3<f32>(HALF, DOWN, HALF) * s;
    let hi = i.at.xyz + vec3<f32>(HALF, UP, HALF) * s;
    let inv = 1.0 / select(d, vec3<f32>(1e-6), abs(d) < vec3<f32>(1e-6));
    let ta = (lo - o) * inv;
    let tb = (hi - o) * inv;
    let t0 = max(max(max(min(ta.x, tb.x), min(ta.y, tb.y)), min(ta.z, tb.z)), 0.03);
    var t1 = min(min(max(ta.x, tb.x), max(ta.y, tb.y)), max(ta.z, tb.z));
    if t1 <= t0 {
        return vec4<f32>(0.0);
    }
    // Profondeur à l'écran le long du rayon (elle varie droit avec la distance) : le regard
    // s'arrête au premier bloc. (Depuis la caméra, comme les matrices.)
    let c0 = view_proj * vec4<f32>(d * t0, 1.0);
    let c1 = view_proj * vec4<f32>(d * t1, 1.0);
    if depth > 0.0 {
        // c.z / c.w = depth  ⇒  position le long du segment (profondeur inversée).
        let a0 = c0.z - depth * c0.w;
        let a1 = c1.z - depth * c1.w;
        if a0 < 0.0 {
            return vec4<f32>(0.0);
        }
        if a1 < 0.0 {
            t1 = t0 + (t1 - t0) * a0 / (a0 - a1);
        }
    }
    let amb = mix(0.06, 1.0, g.light.x);
    let sun = normalize(g.sun.xyz + vec3<f32>(0.0, 1e-4, 0.0));
    let n = clamp(ceil((t1 - t0) / (0.13 * s)), 6.0, 40.0);
    let ds = (t1 - t0) / n;
    var t = t0 + ds * dither(i.clip.xy);
    var fire = vec3<f32>(0.0);
    var smoke = vec3<f32>(0.0);
    var through = 1.0;
    for (var k = 0; k < 40; k++) {
        if t >= t1 || through < 0.02 {
            break;
        }
        let f = field(o + d * t, i.at, i.misc, amb, sun);
        if f.sigma > 0.0005 || f.emit.r > 0.0005 {
            let a = 1.0 - exp(-f.sigma * ds);
            fire += through * f.emit * ds;
            smoke += through * a * f.tint;
            through *= 1.0 - a;
        }
        t += ds;
    }
    // Point du regard le plus près du centre (pas derrière un bloc) : l'éclair et l'onde de
    // choc se calculent là, sans pas.
    let tc = clamp(dot(i.at.xyz - o, d), t0, t1);
    let near = length(o + d * tc - i.at.xyz) / s;
    // L'éclair : un dixième de seconde de blanc autour du point d'explosion (ajouté après
    // le plafond du feu : il reste blanc).
    let len = select(0.1, 0.14, flash);
    let spark = pow(max(1.0 - tau / len, 0.0), 2.0);
    var white = vec3<f32>(0.0);
    if spark > 0.0 {
        let wide = select(1.0, 1.6, flash);
        let col = select(vec3<f32>(1.0, 0.93, 0.78), vec3<f32>(0.92, 0.96, 1.0), flash);
        white = col * (spark * select(1.5, 2.2, flash) * exp(-near * near / (wide * wide)));
    }
    // L'onde de choc : un anneau pâle qui file (26 blocs par seconde), vu par sa tranche.
    if !flash && tau < 0.16 {
        let wave = 26.0 * tau;
        let e = (near - wave) / 0.16;
        fire += vec3<f32>(0.9, 0.92, 1.0) * (0.16 * exp(-e * e) * pow(1.0 - tau / 0.16, 2.0) * through);
    }
    // Le feu s'ajoute sans virer au blanc sale (la couleur est gardée, son éclat plafonne).
    let top = max(fire.r, max(fire.g, fire.b));
    fire *= (1.0 - exp(-top * 1.25)) / max(top, 1e-4);
    return vec4<f32>(min(fire + white, vec3<f32>(1.0)) + smoke, 1.0 - through);
}

@fragment
fn fs_main(i: VOut) -> @location(0) vec4<f32> {
    // Dans la passe du monde : les faces avant de la boîte, cachées par ce qui est devant.
    return blast(i, g.view_proj, 0.0);
}

@fragment
fn fs_post(i: VOut) -> @location(0) vec4<f32> {
    // Après l'anticrénelage : la profondeur du monde dit où le regard s'arrête.
    let dims = vec2<f32>(textureDimensions(scene_depth));
    let px = clamp((i.ndc * vec2<f32>(0.5, -0.5) + 0.5) * dims, vec2<f32>(0.0), dims - 1.0);
    return blast(i, g.cur_view_proj, textureLoad(scene_depth, vec2<i32>(px), 0));
}
