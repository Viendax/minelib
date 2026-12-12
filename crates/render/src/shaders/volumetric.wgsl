// Minelib — lumière volumétrique des lumières dynamiques (rayons dans la brume, la fumée, la
// poussière). Calculée en demi- ou quart de résolution : pour chaque pixel, marche le long du
// regard dans le volume de chaque lumière de sa tuile (sphère ou cône), diffusion de
// Henyey-Greenstein, absorption de Beer-Lambert, ombres (atlas) et gobo dans le faisceau, bruit
// qui dérive. Deux couches par pixel quand ceux de l'image du monde qu'il couvre sont à des
// distances très différentes (bord d'un objet, trous d'un feuillage) : la lumière jusqu'à la
// surface la plus proche, et jusqu'à la plus lointaine. Recomposée en pleine résolution par
// vl_composite.wgsl, chaque pixel prenant la couche de sa propre profondeur. dynlights.wgsl est
// ajouté à la suite.
// (v223) Deux images : les lumières posées (gardées et reprises d'une image à l'autre par
// `fs_temporal`, vl_composite.wgsl) et les lumières portées (lampe torche, torche tenue :
// elles bougent avec la caméra, calculées à chaque image). L'image des lumières posées
// déborde de l'écran d'une marge (`vf.margin`) : en tournant, ce qui entre à l'écran est déjà
// calculé. Chaque image, l'échantillon bouge un peu dans son carré de pixels (`vf.jitter`).
// D'après la marche volumétrique d'IRLights (MIT, qualet), réécrite pour Minelib.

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
    screen: vec4<f32>,
    clip: vec4<f32>,
    held_pos: vec4<f32>,
    held_color: vec4<f32>,
    // x = raytracing activé, yzw = coin bas de la grille de blocs.
    rt: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
// (v496) Textures des blocs : la couleur des verres que traverse le regard (`vl_glass`).
@group(0) @binding(1) var blocks: texture_2d_array<f32>;
@group(0) @binding(2) var block_sampler: sampler;
// (v223) Grille de blocs du raytracing (aussi celle des cartes d'ombre) : profondeur de la
// marge hors de l'écran, où l'image du monde n'existe pas.
@group(0) @binding(3) var voxels: texture_3d<u32>;
@group(0) @binding(4) var palette: texture_1d<u32>;
// Profondeur de la scène (pleine résolution) et bruit 3D qui se répète (densité des rayons).
@group(1) @binding(0) var scene_depth: texture_depth_2d;
@group(1) @binding(1) var vnoise: texture_3d<f32>;
@group(1) @binding(2) var vnoise_s: sampler;
// Cases d'écran éclairées (rectangles en NDC) : la passe ne dessine que là.
@group(1) @binding(3) var<storage, read> lit_rects: array<vec4<f32>>;

/// (v223) Image des rayons d'une image à l'autre (voir `fs_temporal` de vl_composite.wgsl,
/// où la même structure est recopiée).
struct VlFrame {
    // Vue-projection de cette image (sans le décalage de l'anticrénelage) et de la
    // précédente, comptées chacune depuis sa caméra (voir `eye_relative`).
    cur_rel: mat4x4<f32>,
    prev_rel: mat4x4<f32>,
    // xyz = caméra − caméra précédente ; w = 1 : l'historique est valable.
    delta: vec4<f32>,
    // x, y = marge autour de l'écran (pixels de l'image des rayons) ; z = pixels du monde
    // par pixel des rayons ; w = 1 : la marge est marchée à cette image.
    margin: vec4<f32>,
    // xy = image du monde (pixels) ; zw = image des rayons, marge comprise (pixels).
    size: vec4<f32>,
    // xy = décalage de l'échantillon dans son carré (pixels du monde) ; z = part de l'image
    // courante quand l'historique est bon ; w = pas de la marge (au plus).
    jitter: vec4<f32>,
    // (v251) Lissage le long des droites épipolaires (voir `fs_temporal`) : x = lumières dans
    // `lights`, y = demi-longueur la plus grande.
    epi: vec4<f32>,
    lights: array<vec4<f32>, 32>,
};
@group(1) @binding(4) var<uniform> vf: VlFrame;

const VL_PI: f32 = 3.14159265;

// Variante compilée à part sans le bruit des rayons (décoché) : la marche tient dans moins de
// registres. Même image.
override VL_NOISE: bool = true;

/// Pixels de l'image du monde par pixel de la lumière volumétrique (2 : demi-résolution,
/// 4 : quart).
fn vl_scale() -> i32 {
    return i32(clamp(dh.misc.w, 1.0, 8.0));
}

/// Cases éclairées, élargies de 4 pixels de l'image du monde (un pixel de l'image
/// volumétrique au quart de la résolution, deux à la moitié) : la recomposition lit aussi
/// les voisins (dont la profondeur, en alpha) ; une même valeur écrite deux fois là où
/// deux rectangles se recouvrent ne change rien. (L'en-tête des lumières n'est pas lisible
/// ici : il n'est lié qu'aux pixels.)
@vertex
fn vs_tiles(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    let e = vec2<f32>(8.0 / max(g.screen.x, 1.0), 8.0 / max(g.screen.y, 1.0));
    let r = lit_rects[ii];
    let c = dl_rect_corner(vi, vec4<f32>(r.x - e.x, r.y + e.y, r.z + e.x, r.w - e.y));
    // (v223) De l'écran à l'image des rayons, plus grande de sa marge.
    return vec4<f32>(vl_to_ext(c.xy), 0.0, 1.0);
}

/// (v223) Point de l'écran (NDC) → même point dans l'image des rayons, marge comprise
/// (NDC de cette image) : l'écran y couvre les pixels `marge` à `marge + taille / k`.
fn vl_to_ext(ndc: vec2<f32>) -> vec2<f32> {
    let k = max(vf.margin.z, 1.0);
    let px = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * vf.size.xy / k + vf.margin.xy;
    let e = px / max(vf.size.zw, vec2<f32>(1.0));
    return vec2<f32>(e.x * 2.0 - 1.0, 1.0 - e.y * 2.0);
}

/// (v223) La marge autour de l'écran (images où elle est marchée) : quatre bandes de l'image
/// des rayons, en NDC de cette image (gauche, droite, haut, bas).
@vertex
fn vs_margin(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    let lo = vf.margin.xy / max(vf.size.zw, vec2<f32>(1.0));
    let hi = vec2<f32>(1.0) - lo;
    // (x0, y0, x1, y1) en coordonnées 0..1 de l'image (y vers le bas).
    var r = vec4<f32>(0.0, 0.0, lo.x, 1.0);
    if ii == 1u {
        r = vec4<f32>(hi.x, 0.0, 1.0, 1.0);
    } else if ii == 2u {
        r = vec4<f32>(lo.x, 0.0, hi.x, lo.y);
    } else if ii == 3u {
        r = vec4<f32>(lo.x, hi.y, hi.x, 1.0);
    }
    let n = vec4<f32>(r.x * 2.0 - 1.0, 1.0 - r.y * 2.0, r.z * 2.0 - 1.0, 1.0 - r.w * 2.0);
    return dl_rect_corner(vi, n);
}

/// Diffusion de Henyey-Greenstein (g > 0 : vers l'avant), normalisée à 1/4π.
fn vl_phase(cos_t: f32, g: f32) -> f32 {
    let gg = g * g;
    let den = 1.0 + gg - 2.0 * g * cos_t;
    return (1.0 / (4.0 * VL_PI)) * (1.0 - gg) / (den * sqrt(max(den, 1e-6)));
}

/// Entrée et sortie (t) du rayon `o + t d` dans le cône de sommet `apex`, d'axe `axis`, de
/// demi-angle de cosinus `c`, coupé à la hauteur `h` ; (−1, −1) s'il le manque.
fn vl_ray_cone(o: vec3<f32>, d: vec3<f32>, apex: vec3<f32>, axis: vec3<f32>, c: f32, h: f32) -> vec2<f32> {
    let co = o - apex;
    let cos2 = c * c;
    let dv = dot(d, axis);
    let cov = dot(co, axis);
    let cosq = dot(co, co);
    let inside = cov >= 0.0 && cov <= h && cov * cov >= cosq * cos2;
    let a = dv * dv - cos2;
    let b = dv * cov - dot(d, co) * cos2;
    let cc = cov * cov - cosq * cos2;
    var t1 = -1.0;
    var t2 = -1.0;
    if abs(a) < 1e-6 {
        if abs(b) > 1e-6 {
            t1 = -0.5 * cc / b;
            t2 = t1;
        }
    } else {
        let disc = b * b - a * cc;
        if disc >= 0.0 {
            let sq = sqrt(disc);
            let ta = (-b - sq) / a;
            let tb = (-b + sq) / a;
            t1 = min(ta, tb);
            t2 = max(ta, tb);
        }
    }
    let ax1 = cov + t1 * dv;
    let ax2 = cov + t2 * dv;
    let v1 = t1 > 0.0 && ax1 >= 0.0 && ax1 <= h;
    let v2 = t2 > 0.0 && ax2 >= 0.0 && ax2 <= h;
    var tcap = -1.0;
    var cap_ok = false;
    if abs(dv) > 1e-6 {
        let t = (h - cov) / dv;
        if t > 0.0 {
            let pa = o + t * d - apex;
            let radial2 = dot(pa, pa) - h * h;
            let cap_r2 = h * h * (1.0 - cos2) / max(cos2, 1e-6);
            if radial2 <= cap_r2 {
                tcap = t;
                cap_ok = true;
            }
        }
    }
    if inside {
        var tf = 1e30;
        if v1 {
            tf = min(tf, t1);
        }
        if v2 {
            tf = min(tf, t2);
        }
        if cap_ok {
            tf = min(tf, tcap);
        }
        return select(vec2<f32>(0.0, tf), vec2<f32>(-1.0), tf > 1e29);
    }
    var te = 1e30;
    var tx = -1.0;
    if v1 {
        te = min(te, t1);
        tx = max(tx, t1);
    }
    if v2 {
        te = min(te, t2);
        tx = max(tx, t2);
    }
    if cap_ok {
        te = min(te, tcap);
        tx = max(tx, tcap);
    }
    return select(vec2<f32>(te, tx), vec2<f32>(-1.0), tx <= 0.0 || te > 1e29 || te >= tx);
}

/// Densité du bruit (moyenne ≈ 0,5) au point `p` : deux octaves d'un bruit 3D qui se répète,
/// emporté par le vent.
fn vl_noise(p: vec3<f32>, w2: f32) -> f32 {
    let scale = max(dh.vl_b.y, 0.05);
    let wind = dh.vl_b.w * dh.vl_b.z * vec3<f32>(1.2, 0.4, 0.8);
    let q = (p + wind) / (scale * 32.0);
    let a = textureSampleLevel(vnoise, vnoise_s, q, 0.0).r;
    let b = textureSampleLevel(vnoise, vnoise_s, q * 2.53 + vec3<f32>(0.31, 0.53, 0.47), 0.0).r;
    return mix(a, b, w2);
}

/// Visibilité (1 éclairé, 0 dans l'ombre des murs) de la lumière `L` au point `q` du faisceau.
fn vl_shadow_at(L: DynLight, fr: DlFrame, q: vec3<f32>, range: f32) -> f32 {
    let to = q - L.pos_range.xyz;
    let dist = max(length(to), 1e-4);
    let su = dl_shadow_uv(L, fr, to / dist);
    return select(1.0, textureSampleCompareLevel(shadow_atlas, shadow_cmp, su.xy, dist / range - 0.002), su.z > 0.5);
}

/// (v496) « À travers du verre, je devrais voir les rayons de la couleur du verre, et que ce
/// soit cohérent quand il y a plusieurs couches, comme pour la lumière qui arrive au sol »
/// (Viendax, 12 décembre). Les rayons étaient ajoutés à l'image tels quels, par-dessus le verre :
/// un faisceau blanc vu à travers une vitre rouge restait blanc. Les surfaces de verre que
/// traverse le regard sont suivies case par case dans la grille de blocs (comme `dl_glass_exact`
/// de dynlights_glass.wgsl pour la lumière qui arrive sur une surface : même filtre, au texel de
/// chaque face), une fois par pixel des rayons ; chaque pas de la marche prend ensuite le filtre
/// des verres qui sont entre lui et la caméra. `VL_GLASS` surfaces au plus (les suivantes
/// comptent à partir de la dernière gardée).
const VL_GLASS: u32 = 4u;

/// Les verres vus le long d'un regard : leur nombre, la distance de chaque surface (`t`, dans
/// l'ordre), et ce que laissent passer toutes celles jusqu'à elle (`f0` … `f3`). (Ni tableau ni
/// indice calculé : rien que les compilateurs de shaders de DirectX et de Metal puissent
/// refuser.)
struct VlGlass {
    n: u32,
    t: vec4<f32>,
    f0: vec3<f32>,
    f1: vec3<f32>,
    f2: vec3<f32>,
    f3: vec3<f32>,
};

/// Ce que laisse passer une surface de verre traversée (`dg_pass` de dynlights_glass.wgsl) :
/// Fresnel (Schlick, 4 % de face), puis la couche teintée (Beer-Lambert, plus épaisse en biais).
fn vg_pass(c: vec4<f32>, cosi: f32) -> vec3<f32> {
    let mu = clamp(cosi, 0.0, 1.0);
    let fresnel = 1.0 - (0.04 + 0.96 * pow(1.0 - mu, 5.0));
    let depth = clamp(c.a, 0.0, 1.0) / max(mu, 0.2);
    return fresnel * pow(clamp(c.rgb, vec3<f32>(1e-4), vec3<f32>(1.0)), vec3<f32>(depth));
}

/// Filtre de la face d'un bloc de verre (`pal` : ses textures) traversée à la distance `t`,
/// perpendiculaire à l'axe `axis` (`dg_face` de dynlights_glass.wgsl). `exit` : la face par où
/// le regard sort de la case.
fn vg_face(o: vec3<f32>, d: vec3<f32>, t: f32, axis: i32, step: vec3<i32>, pal: vec4<u32>, exit: bool) -> vec3<f32> {
    let p = o + d * t;
    var uv = vec2<f32>(p.x, p.z);
    var layer = select(pal.z, pal.x, (step.y < 0) != exit);
    var cosi = abs(d.y);
    if axis == 0 {
        uv = vec2<f32>(p.z, -p.y);
        layer = pal.y;
        cosi = abs(d.x);
    } else if axis == 2 {
        uv = vec2<f32>(p.x, -p.y);
        layer = pal.y;
        cosi = abs(d.z);
    }
    let c = textureSampleLevel(blocks, block_sampler, fract(uv), i32(layer), 0.0);
    return vg_pass(c, cosi);
}

/// Une surface de verre de plus à la distance `t` : `filt` passe après elle (avec toutes
/// celles d'avant). Au-delà de `VL_GLASS`, la dernière gardée prend le filtre des suivantes.
fn vg_push(gl: VlGlass, t: f32, filt: vec3<f32>) -> VlGlass {
    var o = gl;
    if o.n == 0u {
        o.t.x = t;
        o.f0 = filt;
    } else if o.n == 1u {
        o.t.y = t;
        o.f1 = filt;
    } else if o.n == 2u {
        o.t.z = t;
        o.f2 = filt;
    } else {
        if o.n == 3u {
            o.t.w = t;
        }
        o.f3 = filt;
    }
    o.n = min(o.n + 1u, VL_GLASS);
    return o;
}

/// Ce que laissent passer les verres `gl` entre la caméra et la distance `t` du regard.
fn vg_seen(gl: VlGlass, t: f32) -> vec3<f32> {
    var seen = vec3<f32>(1.0);
    if gl.n > 0u && t > gl.t.x {
        seen = gl.f0;
    }
    if gl.n > 1u && t > gl.t.y {
        seen = gl.f1;
    }
    if gl.n > 2u && t > gl.t.z {
        seen = gl.f2;
    }
    if gl.n > 3u && t > gl.t.w {
        seen = gl.f3;
    }
    return seen;
}

/// Les verres que traverse le regard parti de `o` vers `d`, jusqu'à `max_t` (la surface au bout
/// du regard, ou la portée des rayons). Un amas de blocs de verre collés compte ses deux
/// surfaces (l'entrée et la sortie, pas de face entre eux) ; une vitre, ses deux faces à
/// l'entrée de sa case ; la caméra dans du verre : la sortie seule. Hors de la grille de blocs,
/// rien n'est connu : la suite du regard garde le filtre des verres déjà vus. Le regard n'est
/// suivi que dans la boîte qui contient tous les verres de la grille (`dh.glass_lo`,
/// `dh.glass_hi`) : la plupart des regards n'y passent pas, ou peu.
fn vl_glass(o: vec3<f32>, d: vec3<f32>, max_t: f32) -> VlGlass {
    var gl = VlGlass(0u, vec4<f32>(0.0), vec3<f32>(1.0), vec3<f32>(1.0), vec3<f32>(1.0), vec3<f32>(1.0));
    // La part du regard dans la boîte des verres (une direction presque nulle sur un axe : en
    // dehors de la boîte sur cet axe, jamais dedans ; dedans, toujours).
    let safe = select(d, vec3<f32>(1e-6), abs(d) < vec3<f32>(1e-6));
    let ta = (dh.glass_lo.xyz - o) / safe;
    let tb = (dh.glass_hi.xyz - o) / safe;
    let t_in = max(max(min(ta.x, tb.x), min(ta.y, tb.y)), max(min(ta.z, tb.z), 0.0));
    let t_out = min(min(max(ta.x, tb.x), max(ta.y, tb.y)), min(max(ta.z, tb.z), max_t));
    if t_out <= t_in {
        return gl;
    }
    // Depuis un rien avant la boîte (la caméra, si elle est dedans), jusqu'à un bloc et demi
    // après : la sortie du dernier verre.
    let t0 = max(t_in - 0.01, 0.0);
    let t_end = t_out + 1.5;
    let vox = vec3<i32>(textureDimensions(voxels));
    let origin = vec3<i32>(g.rt.yzw);
    var cell = vec3<i32>(floor(o + d * t0));
    let step = vec3<i32>(sign(d));
    let inv = 1.0 / max(abs(d), vec3<f32>(1e-6));
    // Distances (depuis `o`) des prochaines limites de case, comme si la marche était partie
    // de `o`.
    var t_max = (select(vec3<f32>(cell), vec3<f32>(cell) + 1.0, d > vec3<f32>(0.0)) - o) * sign(d) * inv;
    t_max = select(t_max, vec3<f32>(1e9), abs(d) < vec3<f32>(1e-6));
    var t = t0;
    var axis = 1;
    var filt = vec3<f32>(1.0);
    var in_glass = false;
    var glass_pal = vec4<u32>(0u);
    let n = min(i32(ceil((t_end - t0) * 1.8)) + 3, 400);
    for (var i = 0; i < 400; i++) {
        if i >= n {
            break;
        }
        if i > 0 {
            if t_max.x < t_max.y && t_max.x < t_max.z {
                t = t_max.x;
                cell.x += step.x;
                t_max.x += inv.x;
                axis = 0;
            } else if t_max.y < t_max.z {
                t = t_max.y;
                cell.y += step.y;
                t_max.y += inv.y;
                axis = 1;
            } else {
                t = t_max.z;
                cell.z += step.z;
                t_max.z += inv.z;
                axis = 2;
            }
        }
        if t > max_t || t > t_end {
            break;
        }
        let l = cell - origin;
        if any(l < vec3<i32>(0)) || any(l >= vox) {
            break;
        }
        let id = textureLoad(voxels, l, 0).r & 4095u;
        var pal = vec4<u32>(0u);
        var pane = false;
        if id != 0u {
            pal = textureLoad(palette, i32(id), 0);
            pane = (textureLoad(palette, i32(id) + 4096, 0).w & 3u) == 2u;
        }
        let glass = id != 0u && ((pal.w >> 11u) & 1u) == 1u;
        // Sortie d'un amas de blocs de verre : sa surface, vue de dedans.
        if in_glass && !(glass && !pane) {
            filt *= vg_face(o, d, t, axis, step, glass_pal, true);
            in_glass = false;
            gl = vg_push(gl, t, filt);
        }
        if glass {
            if pane {
                let f = vg_face(o, d, t, axis, step, pal, false);
                filt *= f * f;
                gl = vg_push(gl, t, filt);
            } else {
                if !in_glass && i > 0 {
                    filt *= vg_face(o, d, t, axis, step, pal, false);
                    gl = vg_push(gl, t, filt);
                }
                in_glass = true;
                glass_pal = pal;
            }
        }
    }
    return gl;
}

/// Lumière diffusée le long d'un rayon : jusqu'à la surface la plus proche (`near`) et jusqu'à
/// la plus lointaine (`far`) des pixels couverts (égales quand ils sont à la même distance).
struct VlLayers {
    near: vec3<f32>,
    far: vec3<f32>,
    // (v223) Les mêmes couches, pour les lumières portées (lampe torche, torche tenue).
    near_d: vec3<f32>,
    far_d: vec3<f32>,
    // (v242) Distance moyenne de la lumière reçue des lumières posées (pondérée par elle),
    // jusqu'à la surface proche et jusqu'à la lointaine ; 0 : aucune.
    tc_near: f32,
    tc_far: f32,
};

/// Lumière diffusée vers la caméra `o`, direction `d`, par les lumières de la tuile dont le
/// masque commence au mot `base` de `dtiles` : jusqu'à `cut_t` (surface la plus proche) et
/// jusqu'à `max_t` (la plus lointaine, ou distance maximale). `cut_t` ≥ `max_t` : une seule
/// couche, la marche d'avant. (v223) `margin` : pixel de la marge hors de l'écran (lumières
/// posées seulement, moins de pas : il prépare ce qui va entrer à l'écran).
fn dyn_volumetric(o: vec3<f32>, d: vec3<f32>, cut_t: f32, max_t: f32, dither: f32, base: u32, margin: bool) -> VlLayers {
    var result = vec3<f32>(0.0);
    var result_near = vec3<f32>(0.0);
    var result_d = vec3<f32>(0.0);
    var result_near_d = vec3<f32>(0.0);
    var cw = 0.0;
    var ct = 0.0;
    var cw_n = 0.0;
    var ct_n = 0.0;
    let count = dh.counts.x;
    if count == 0u || max_t < 0.01 {
        return VlLayers(result, result, result, result, 0.0, 0.0);
    }
    let words = dl_tile_words(count);
    let flags = dh.vl_c.w;
    let shadows_on = (flags & DL_VL_SHADOWS) != 0u && (flags & DL_SHADOWS) != 0u;
    let noise_on = VL_NOISE && (flags & DL_VL_NOISE) != 0u && dh.vl_b.x > 0.0;
    var step_max = i32(clamp(dh.vl_c.x, 1u, 96u));
    if margin {
        step_max = min(step_max, max(i32(vf.jitter.w), 4));
    }
    let sh_stride = i32(clamp(dh.vl_c.y, 1u, 8u));
    let nz_stride = i32(clamp(dh.vl_c.z, 1u, 8u));
    let tip_r2 = max(dh.vl_a.w * dh.vl_a.w, 1e-4);
    // force × exp(−x) < 2⁻²⁴ dès que x ≥ 17 + ln(force) (e⁻¹⁷ ≈ 4,1·10⁻⁸ < 2⁻²⁴ ≈ 6·10⁻⁸) ;
    // force nulle : jamais de lueur.
    let tip_cut = select(0.0, tip_r2 * (17.0 + log(max(dh.vl_a.z, 1.0))), dh.vl_a.z != 0.0);
    // Métamorphose : deux tirages du même bruit à des décalages qui changent, mélangés.
    let morph = dh.vl_b.w * dh.misc.y;
    let morph_k = floor(morph);
    let morph_f = morph - morph_k;
    let morph_on = dh.misc.y > 0.0;
    let off0 = fract(vec3<f32>(0.1031, 0.1030, 0.0973) * morph_k * 13.7) * 97.0;
    let off1 = fract(vec3<f32>(0.1031, 0.1030, 0.0973) * (morph_k + 1.0) * 13.7) * 97.0;
    // (v496) Les verres que traverse le regard (`vl_glass`) : cherchés à la première lumière qui
    // a des rayons sur ce regard, s'il y a du verre dans la grille de blocs (`DL_GLASS_AROUND`).
    // À tous les crans d'économie : un faisceau qui changerait de couleur d'un cran à l'autre se
    // verrait.
    let glass_on = (flags & DL_GLASS_AROUND) != 0u;
    var glass_known = false;
    var gl = VlGlass(0u, vec4<f32>(0.0), vec3<f32>(1.0), vec3<f32>(1.0), vec3<f32>(1.0), vec3<f32>(1.0));
    for (var w = 0u; w < words; w++) {
        var bits = dtiles[base + w];
        loop {
            if bits == 0u {
                break;
            }
            let b = firstTrailingBit(bits);
            bits = bits & (bits - 1u);
            let idx = min(w * 32u + b, count - 1u);
            // (v431) Une lumière sans rayons (force nulle : taches des lasers, stroboscopes,
            // lumières des blocs) n'ajoute rien (`col` nul, pas de segment) : vue à sa force
            // seule, sans lire ses 208 octets. Sur la scène de soirée, la plupart de celles d'une
            // tuile.
            if dlights[idx].vol.z <= 0.0 {
                continue;
            }
            let L = dlights[idx];
            // (v223) Lumière portée (elle bouge avec celui qui la tient) : dans l'image
            // calculée à chaque image, jamais dans la marge.
            let carried = L.shadow.w > 0.5;
            if margin && carried {
                continue;
            }
            let col = L.color.rgb * max(L.vol.z, 0.0);
            let lp = L.pos_range.xyz;
            let range = max(L.pos_range.w, 0.001);
            let spot = L.dir_type.w > 0.5;
            var tn = -1.0;
            var tf = -1.0;
            if dot(col, col) > 1e-8 {
                // (v365) Le cône ne borne la marche que s'il est aigu (demi-angle de moins de
                // 90°, cosinus positif) : `vl_ray_cone` ne connaît que celui-là. Un faisceau
                // plus large marche dans toute la sphère de la portée, comme une lumière
                // ponctuelle ; chaque pas compte toujours le bord du faisceau.
                if spot && L.cone.x > 0.0 {
                    let tt = vl_ray_cone(o, d, lp, normalize(L.dir_type.xyz), L.cone.x, range);
                    tn = max(tt.x, 0.0);
                    tf = select(-1.0, min(tt.y, max_t), tt.x >= 0.0);
                } else {
                    let oc = o - lp;
                    let bb = dot(oc, d);
                    let c = dot(oc, oc) - range * range;
                    let disc = bb * bb - c;
                    if disc >= 0.0 {
                        let sq = sqrt(disc);
                        tn = max(-bb - sq, 0.0);
                        tf = min(-bb + sq, max_t);
                    }
                }
            }
            let seg = tf - tn;
            if seg > 0.0 {
                if glass_on && !glass_known {
                    gl = vl_glass(o, d, max_t);
                    glass_known = true;
                }
                // Repère, case de la carte d'ombre et gobo : une fois pour tout le rayon.
                let fr = dl_frame(L);
                let g_hg = clamp(L.vol.x, -0.95, 0.95);
                let ext = max(L.vol.y, 1e-4);
                let axis = normalize(L.dir_type.xyz);
                // Pas : plus fins sur un court segment (au moins 16, jusqu'au maximum dès 24 blocs).
                let steps = clamp(i32(ceil(seg * f32(step_max) / 24.0)), min(16, step_max), step_max);
                // Deux parties quand la surface proche coupe le faisceau : devant elle (`n1`
                // pas, au moins la moitié : la couche proche reste aussi fine), puis derrière
                // jusqu'à la surface lointaine. Même nombre de pas en tout ; une seule partie
                // (la marche d'avant) quand tout est à la même distance.
                let cut = clamp(cut_t, tn, tf);
                var n1 = steps;
                if cut <= tn {
                    n1 = 0;
                } else if cut < tf {
                    n1 = clamp(i32(ceil(f32(steps) * (cut - tn) / seg)), steps / 2, steps - 1);
                }
                let phase_spot = vl_phase(dot(d, -axis), g_hg);
                // (v242) Point du rayon le plus proche de la lumière, et sa distance (au moins
                // un centième de bloc) : les pas équiangulaires se serrent autour de lui.
                let t0 = dot(lp - o, d);
                let bq = max(length(o + d * t0 - lp), 0.01);
                // Ombres des murs : un échantillon tous les `sh_stride` pas depuis le début de
                // chaque suite de pas, aux mêmes pas pour tous les pixels ; un pas qui éclaire
                // prend l'interpolation des deux qui l'encadrent, lus à la demande (aucun là où
                // le faisceau est trop faible pour compter). Le faisceau s'arrête au mur, sans
                // traîner derrière ni passer avant le premier échantillon.
                let sh_on = shadows_on && L.shadow.x > 0.5;
                var acc = vec3<f32>(0.0);
                var acc_n = vec3<f32>(0.0);
                // (v242) Distance de la lumière reçue (moyenne pondérée par elle), jusqu'à la
                // surface proche et jusqu'à la lointaine : la reprise d'une image à l'autre la
                // lit là, pas sur la surface (voir `fs_temporal`).
                var lw = 0.0;
                var lt = 0.0;
                var lw_n = 0.0;
                var lt_n = 0.0;
                for (var part = 0; part < 2; part++) {
                    let n = select(steps - n1, n1, part == 0);
                    let ta = select(cut, tn, part == 0);
                    let tb = select(tf, cut, part == 0);
                    // Absorption de Beer-Lambert depuis l'entrée dans la lumière : plus rien
                    // ne compte au-delà de 98 %.
                    if n > 0 && tb > ta && exp(-ext * (ta - tn)) >= 0.02 {
                        let h = (tb - ta) / f32(n);
                        // Octave fine du bruit effacée quand le pas ne la voit plus
                        // (scintillement).
                        let w2 = 0.35 * clamp(dh.vl_b.y / (2.53 * h), 0.0, 1.0);
                        // (v242) Deux suites de pas : régulière (la moitié, au moins un) et
                        // équiangulaire (l'autre moitié : des pas d'angle égal vus de la
                        // lumière, serrés près d'elle, où ses faisceaux sont fins, lâches au
                        // loin), mêlées par la pondération d'équilibre de Veach : la même lumière
                        // en moyenne, sans le bruit près de la source (un feuillage autour d'une
                        // lumière en fait des faisceaux très fins, que les pas réguliers
                        // touchaient au hasard).
                        let ang = vec2<f32>(atan2(ta - t0, bq), atan2(tb - t0, bq));
                        let dang = max(ang.y - ang.x, 1e-6);
                        let n_e = n / 2;
                        let n_u = n - n_e;
                        let pu = f32(n_u) / (tb - ta);
                        for (var q = 0; q < 2; q++) {
                            let eq = q == 1;
                            let m = select(n_u, n_e, eq);
                            if m <= 0 {
                                continue;
                            }
                            let u0 = select(dither, fract(dither + 0.5), eq);
                            let last = m - 1;
                            // Intervalle d'ombre [sh_a, sh_b] du pas, 1 / sa longueur,
                            // échantillons lus (`loaded`), et celui du bout du précédent
                            // resservi (`b_ok`). (Dernier bout plus court qu'un intervalle : sa
                            // valeur de départ.)
                            var sh_a = 0;
                            var sh_b = select(0, sh_stride, sh_stride <= last);
                            var inv = 1.0 / f32(max(sh_b, 1));
                            var loaded = false;
                            var b_ok = false;
                            var vis_a = 1.0;
                            var vis_b = 1.0;
                            // Avant le premier échantillon, un pas trop faible pour en lire un ne
                            // compte pas (au plus 1 % du faisceau, à son bord) : rien ne passe
                            // sans avoir été vu.
                            var vis = select(1.0, 0.0, sh_on);
                            var nz = 0.5;
                            for (var s = 0; s < 96; s++) {
                                if s >= m {
                                    break;
                                }
                                if s == sh_b && s > sh_a {
                                    sh_a = sh_b;
                                    sh_b = select(sh_a, sh_a + sh_stride, sh_a + sh_stride <= last);
                                    inv = 1.0 / f32(max(sh_b - sh_a, 1));
                                    b_ok = loaded;
                                    loaded = false;
                                }
                                let t = vl_seq_t(eq, f32(s) + u0, f32(m), ta, tb, t0, bq, ang);
                                let tr = exp(-ext * (t - tn));
                                if tr < 0.02 {
                                    break;
                                }
                                let p = o + d * t;
                                let to_l = lp - p;
                                let dist = length(to_l);
                                let l = to_l / max(dist, 1e-6);
                                let fall = max(1.0 - dist / range, 0.0);
                                // (v365) La même baisse avec la distance pour les deux sortes,
                                // réglée par lumière (`tint.z`) : 0, en ligne droite (ce que
                                // faisait un projecteur : `fall`) ; 1, au carré (ce que faisait
                                // une lumière ponctuelle : `fall * fall`) ; entre les deux, de
                                // l'un à l'autre.
                                var att = fall * mix(1.0, fall, L.tint.z);
                                var phase = phase_spot;
                                if spot {
                                    let cone = clamp((dot(-l, axis) - L.cone.x) / max(L.cone.y - L.cone.x, 1e-6), 0.0, 1.0);
                                    att *= cone;
                                    if att > 0.0 {
                                        att *= dl_cookie(p, L, fr);
                                    }
                                    // (v365) Faisceau de plus de 180° (cosinus de son bord sous
                                    // zéro) : sa directivité passe de son axe à la direction
                                    // vraie de la lumière, celle d'une lumière ponctuelle une fois
                                    // ouvert à 360° (cosinus −1).
                                    if L.cone.x < 0.0 {
                                        phase = vl_phase(mix(dot(d, -axis), dot(d, l), -L.cone.x), g_hg);
                                    }
                                } else {
                                    // (v242) Angle entre la lumière qui va de la source au point
                                    // (−l) et celle qui en repart vers la caméra (−d) : vers
                                    // l'avant quand on regarde la lumière. C'était l'inverse
                                    // (« je ne vois pas les rayons qui passent devant moi, on
                                    // dirait qu'ils sont derrière le bloc ») ; un projecteur
                                    // prend son axe, dans le bon sens.
                                    phase = vl_phase(dot(d, l), g_hg);
                                }
                                if att > 0.0 {
                                    if sh_on && att > 0.01 {
                                        if !loaded {
                                            if b_ok {
                                                vis_a = vis_b;
                                            } else {
                                                let ts = vl_seq_t(eq, f32(sh_a) + u0, f32(m), ta, tb, t0, bq, ang);
                                                vis_a = vl_shadow_at(L, fr, o + d * ts, range);
                                            }
                                            vis_b = vis_a;
                                            if sh_b > sh_a {
                                                let ts = vl_seq_t(eq, f32(sh_b) + u0, f32(m), ta, tb, t0, bq, ang);
                                                vis_b = vl_shadow_at(L, fr, o + d * ts, range);
                                            }
                                            loaded = true;
                                        }
                                        vis = mix(vis_a, vis_b, f32(s - sh_a) * inv);
                                    }
                                    // Lueur à la source : au-delà de `tip_cut`, force × exp(−d²/r²)
                                    // reste sous le demi-écart entre 1,0 et le f32 suivant (2⁻²⁴) :
                                    // la somme vaudrait 1,0 exactement. Même valeur, une
                                    // exponentielle de moins.
                                    var tip = 1.0;
                                    let tq = dist * dist;
                                    if tq < tip_cut {
                                        tip = 1.0 + dh.vl_a.z * exp(-tq / tip_r2);
                                    }
                                    var ins = att * vis * phase * exp(-ext * dist) * tip;
                                    if noise_on && ins > 1e-5 {
                                        if s % nz_stride == 0 {
                                            if morph_on {
                                                nz = mix(vl_noise(p + off0, w2), vl_noise(p + off1, w2), morph_f);
                                            } else {
                                                nz = vl_noise(p, w2);
                                            }
                                        }
                                        ins *= mix(1.0, 2.0 * nz, dh.vl_b.x);
                                    }
                                    // Pondération d'équilibre : 1 / (densité des pas réguliers +
                                    // densité des pas équiangulaires) en ce point.
                                    let x = t - t0;
                                    let pe = f32(n_e) * bq / (dang * (bq * bq + x * x));
                                    // (v251) Passés par du verre, les rayons en prennent la
                                    // couleur (après lui seulement). (v262) Seulement des
                                    // verres déjà traversés à cette distance.
                                    var colk = col;
                                    if L.tint.x > 0.5 {
                                        colk = col * dl_tint(L, fr, -l, dist, range, false);
                                    }
                                    // (v496) Et vus à travers du verre : de sa couleur aussi
                                    // (les verres entre ce pas et la caméra).
                                    if gl.n > 0u {
                                        colk *= vg_seen(gl, t);
                                    }
                                    let cv = colk * ins * (ext * tr / (pu + pe));
                                    acc += cv;
                                    let cl = cv.r + cv.g + cv.b;
                                    lw += cl;
                                    lt += cl * t;
                                }
                            }
                        }
                    }
                    if part == 0 {
                        acc_n = acc;
                        lw_n = lw;
                        lt_n = lt;
                    }
                }
                if carried {
                    result_d += acc;
                    result_near_d += acc_n;
                } else {
                    result += acc;
                    result_near += acc_n;
                    cw += lw;
                    ct += lt;
                    cw_n += lw_n;
                    ct_n += lt_n;
                }
            }
        }
    }
    let k = dh.vl_a.x * dh.surf.x;
    let tc_n = select(0.0, ct_n / cw_n, cw_n > 0.0);
    let tc_f = select(0.0, ct / cw, cw > 0.0);
    return VlLayers(result_near * k, result * k, result_near_d * k, result_d * k, tc_n, tc_f);
}

/// (v242) Distance du pas d'indice `i` (décalage compris) d'une suite de `n` pas sur
/// [`ta`, `tb`] : régulière (`eq` faux), ou équiangulaire, d'angles égaux vus de la lumière,
/// autour du point `t0` du rayon qui en est le plus proche (à la distance `b`, angles des
/// bouts `ang`).
fn vl_seq_t(eq: bool, i: f32, n: f32, ta: f32, tb: f32, t0: f32, b: f32, ang: vec2<f32>) -> f32 {
    let u = i / n;
    if eq {
        return clamp(t0 + b * tan(mix(ang.x, ang.y, u)), ta, tb);
    }
    return mix(ta, tb, u);
}

/// (v223) Distance de la première case pleine de la grille de blocs le long de `o + t d`
/// (au plus `max_t`, 1e9 sans rien) : la profondeur d'un pixel de la marge, hors de l'écran.
/// Torches et plantes laissées de côté ; un bloc non plein compte dès sa case.
fn vl_voxel_depth(o: vec3<f32>, d: vec3<f32>, max_t: f32) -> f32 {
    let vox = vec3<i32>(textureDimensions(voxels));
    let origin = vec3<i32>(g.rt.yzw);
    var cell = vec3<i32>(floor(o));
    let step = vec3<i32>(sign(d));
    let inv = 1.0 / max(abs(d), vec3<f32>(1e-6));
    var t_max = (select(vec3<f32>(cell), vec3<f32>(cell) + 1.0, d > vec3<f32>(0.0)) - o) * sign(d) * inv;
    t_max = select(t_max, vec3<f32>(1e9), abs(d) < vec3<f32>(1e-6));
    var t = 0.0;
    let n = min(i32(ceil(max_t * 1.8)) + 3, 400);
    for (var i = 0; i < 400; i++) {
        if i >= n || t > max_t {
            break;
        }
        let l = cell - origin;
        if any(l < vec3<i32>(0)) || any(l >= vox) {
            break;
        }
        let id = textureLoad(voxels, l, 0).r & 4095u;
        if id != 0u && i > 0 {
            let pw = textureLoad(palette, i32(id), 0).w;
            let torch = (pw >> 8u) & 7u;
            let kind = textureLoad(palette, i32(id) + 4096, 0).w & 3u;
            // (v251) Le verre (bit 11) ne cache rien : les rayons le traversent.
            if torch == 0u && kind != 3u && ((pw >> 11u) & 1u) == 0u {
                return t;
            }
        }
        if t_max.x < t_max.y && t_max.x < t_max.z {
            t = t_max.x;
            cell.x += step.x;
            t_max.x += inv.x;
        } else if t_max.y < t_max.z {
            t = t_max.y;
            cell.y += step.y;
            t_max.y += inv.y;
        } else {
            t = t_max.z;
            cell.z += step.z;
            t_max.z += inv.z;
        }
    }
    return 1e9;
}

/// (v223) Les deux images de la marche : lumières posées (`placed`) et portées (`carried`).
struct VlOut {
    @location(0) placed: vec4<u32>,
    @location(1) carried: vec4<u32>,
};

fn vl_pack(n: vec3<f32>, dn: f32, f: vec3<f32>, df: f32) -> vec4<u32> {
    return vec4<u32>(
        pack2x16float(n.rg),
        pack2x16float(vec2<f32>(n.b, dn)),
        pack2x16float(f.rg),
        pack2x16float(vec2<f32>(f.b, df)),
    );
}

@fragment
fn fs_vl(@builtin(position) frag: vec4<f32>) -> VlOut {
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let sc = vl_scale();
    // (v223) Case de l'écran (pixels des rayons) : l'image des rayons déborde de la marge.
    let cell = vec2<i32>(floor(frag.xy)) - vec2<i32>(vf.margin.xy);
    let on_w = (dims + vec2<i32>(sc - 1)) / sc;
    let on_screen = all(cell >= vec2<i32>(0)) && all(cell < on_w);
    let base = cell * sc;
    let full = vec2<f32>(dims);
    let cam = g.cam_pos.xyz;
    // L'échantillon bouge un peu dans son carré à chaque image : repris d'une image à
    // l'autre, l'image des lumières posées est celle de tout le carré (bords nets).
    let mid = vec2<f32>(base) + 0.5 * f32(sc) + vf.jitter.xy;
    let uv = mid / full;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    // Direction du regard tirée des lignes de la matrice (pas d'inverse : voir
    // `dl_view_ray`), et distances des surfaces : proche / profondeur unités de vue.
    let ray = dl_view_ray(g.view_proj, ndc);
    let dir = normalize(ray);
    let unit = length(ray) * g.view_proj[3][2];
    let reach = dh.vl_a.y;
    // Surfaces la plus proche et la plus lointaine des pixels couverts (Z inversé : la plus
    // proche a la plus grande profondeur, le ciel vaut 0).
    var dn = 0.0;
    var df = 1.0;
    if on_screen {
        for (var y = 0; y < sc; y++) {
            for (var x = 0; x < sc; x++) {
                let q = clamp(base + vec2<i32>(x, y), vec2<i32>(0), dims - 1);
                let z = textureLoad(scene_depth, q, 0);
                dn = max(dn, z);
                df = min(df, z);
            }
        }
    } else {
        // (v223) Marge : pas d'image du monde ici, la surface est cherchée dans la grille de
        // blocs (une seule couche).
        let t = vl_voxel_depth(cam, dir, reach);
        dn = select(0.0, unit / max(t, 1e-3), t < 1e8);
        df = dn;
    }
    let t_near = select(1e9, unit / dn, dn > 0.0);
    let t_far = select(1e9, unit / df, df > 0.0);
    // Deux couches seulement au bord d'un objet (surface lointaine plus loin d'un quart au
    // moins : pas sur un sol vu de biais) quand la proche est encore dans la portée des
    // rayons ; sinon la marche s'arrête à la proche, comme avant.
    let cut = min(t_near, reach);
    let max_t = select(cut, min(t_far, reach), t_near < reach && t_far > t_near * 1.25);
    var dither = fract(52.9829189 * fract(0.06711056 * frag.x + 0.00583715 * frag.y));
    if (dh.vl_c.w & DL_DITHER) != 0u {
        dither = fract(dither + dh.misc.x * 0.61803398);
    }
    // Lumières de la tuile du pixel ; dans la marge, celles qui la touchent (une tuile de
    // plus, après celles de l'écran).
    var tile = dh.counts.y * dh.counts.z * dh.counts.w;
    if on_screen {
        tile = dl_tile_base(clamp(mid, vec2<f32>(0.0), full - 1.0), full);
    }
    let c = dyn_volumetric(cam, dir, cut, max_t, dither, tile, !on_screen);
    // Chaque couche avec sa profondeur (demi-flottants) : la recomposition prend, pour chaque
    // pixel, celle qui est à sa distance.
    var o: VlOut;
    o.placed = vl_pack(c.near, dn, c.far, df);
    // (v242) Les profondeurs de l'image des lumières portées ne servaient à rien (ce sont
    // celles des posées) : elles portent la distance moyenne de la lumière reçue des lumières
    // posées, en profondeur (Z inversé, 0 : aucune), lue par la reprise.
    let cn = select(0.0, unit / max(c.tc_near, 1e-3), c.tc_near > 0.0);
    let cf = select(0.0, unit / max(c.tc_far, 1e-3), c.tc_far > 0.0);
    o.carried = vl_pack(c.near_d, cn, c.far_d, cf);
    return o;
}
