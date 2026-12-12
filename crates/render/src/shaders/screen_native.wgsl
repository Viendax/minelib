// Minelib — (v506) la télé à la taille de l'écran quand le monde est dessiné plus petit.
//
// « Sur GPU intégré au CPU, rends l'écran télé parfaitement stp » (Viendax, 12 décembre,
// 19 h 41). Sur la partie graphique intégrée, l'image du monde est dessinée à la moitié de
// l'écran (son échelle de rendu, v448), puis agrandie par l'anticrénelage : la vidéo de la télé
// avec. Ici, chaque télé est redessinée par-dessus l'image agrandie, à la taille de l'écran,
// dans la passe de l'affichage (juste après la copie de l'image anticrénelée, avant la pluie, le
// feu et l'interface).
//
// Ce qui passe devant la télé reste : l'agrandissement d'un pixel de l'écran mêle quatre pixels
// du monde (lecture bilinéaire, taa.wgsl) ; sur ceux qui sont la télé (leur mouvement est
// `SCREEN_MOTION`), la passe du monde a écrit la télé, plus ce qui s'y est ajouté après elle
// (verre, rayons, boules de lumière). Ici, la télé de chacun de ces quatre pixels est recalculée
// exactement (même uv, même lecture, même lissage des boutons à leur taille) : leur écart avec ce
// que contient l'image du monde, c'est ce qui s'est ajouté ; il est rendu par-dessus la télé
// nette. Un pixel du monde plus proche que la télé (un joueur, un bloc devant) : le pixel garde
// l'image agrandie, telle quelle. Autour de la télé (une marge), là où l'agrandissement mêlait la
// télé au fond (un liseré flou) : le fond seul. Ajouté au bout de screen.wgsl (ses fonctions
// `overlay_fw`, la vidéo du groupe 1).

struct NativeScreen {
    // Lignes de la matrice qui mène d'un pixel de l'écran (x, y, 1) à (u, v, 1) × s sur la télé.
    h0: vec4<f32>,
    h1: vec4<f32>,
    h2: vec4<f32>,
    // Profondeur (Z inversé) du plan de la télé au pixel (x, y) : dot(plane.xyz, (x, y, 1)).
    plane: vec4<f32>,
    // Rectangle de pixels à dessiner (x0, y0, x1, y1) : la télé et sa marge.
    rect: vec4<f32>,
    reveal: vec4<f32>,
    cursor: vec4<f32>,
    ripple: vec4<f32>,
};

struct Natives {
    // xy : taille de l'écran ; zw : taille de l'image du monde.
    size: vec4<f32>,
    screens: array<NativeScreen, 16>,
};

@group(0) @binding(1) var<uniform> nat: Natives;
@group(0) @binding(2) var world_color: texture_2d<f32>;
@group(0) @binding(3) var world_motion: texture_2d<f32>;
@group(0) @binding(4) var world_depth: texture_depth_2d;

struct NOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) k: u32,
};

@vertex
fn vs_native(@builtin(vertex_index) vi: u32, @builtin(instance_index) k: u32) -> NOut {
    let r = nat.screens[k].rect;
    var corner = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
    );
    let px = mix(r.xy, r.zw, corner[vi]);
    var o: NOut;
    o.clip = vec4<f32>(px.x / nat.size.x * 2.0 - 1.0, 1.0 - px.y / nat.size.y * 2.0, 0.0, 1.0);
    o.k = k;
    return o;
}

// (u, v, 1) × s de la télé au pixel `px` de l'écran.
fn nat_q(s: NativeScreen, px: vec2<f32>) -> vec3<f32> {
    let p = vec3<f32>(px, 1.0);
    return vec3<f32>(dot(s.h0.xyz, p), dot(s.h1.xyz, p), dot(s.h2.xyz, p));
}

// L'étendue de l'uv sur un pixel de l'écran autour du point `q` (comme `fwidth(uv)`), tirée de
// la matrice : uv = q.xy / q.z, et q varie de (h0.x, h1.x, h2.x) par pixel en x.
fn nat_fw(s: NativeScreen, q: vec3<f32>) -> vec2<f32> {
    let inv = 1.0 / q.z;
    let uv = q.xy * inv;
    let ddx = (vec2<f32>(s.h0.x, s.h1.x) - uv * s.h2.x) * inv;
    let ddy = (vec2<f32>(s.h0.y, s.h1.y) - uv * s.h2.y) * inv;
    return abs(ddx) + abs(ddy);
}

// Ce que montre la télé à l'uv `uv` : la page, ses boutons, le curseur, lissés sur `fw` (comme
// `fs_taa_world`).
fn nat_color(s: NativeScreen, uv: vec2<f32>, fw: vec2<f32>) -> vec3<f32> {
    let page = textureSampleLevel(vid, vid_s, uv, 0.0).rgb;
    return overlay_fw(uv, s.reveal.xy, s.cursor, s.ripple, page, fw);
}

fn nat_in(uv: vec2<f32>, e: f32) -> bool {
    return all(uv >= vec2<f32>(-e)) && all(uv <= vec2<f32>(1.0 + e));
}

// La même que `keep_hue` de taa.wgsl (l'anticrénelage la fait sur ce qu'il agrandit).
fn nat_keep_hue(c: vec3<f32>) -> vec3<f32> {
    let m = max(c.r, max(c.g, c.b));
    if m <= 1.0 {
        return c;
    }
    let white = 1.0 - 1.0 / (1.0 + (m - 1.0) * 0.02);
    let kept = mix(c / m, vec3<f32>(1.0), white);
    return mix(min(c, vec3<f32>(1.0)), kept, smoothstep(1.0, 3.0, m));
}

@fragment
fn fs_native(i: NOut) -> @location(0) vec4<f32> {
    let s = nat.screens[i.k];
    let size = nat.size.xy;
    let isize = nat.size.zw;
    let px = i.clip.xy;
    let q = nat_q(s, px);
    if q.z <= 0.0 {
        discard;
    }
    let uv = q.xy / q.z;
    let inside = nat_in(uv, 0.0);
    // Les quatre pixels du monde que l'agrandissement mêle ici, et leurs poids.
    let t = px / size * isize - vec2<f32>(0.5);
    let t0 = floor(t);
    let f = t - t0;
    let scale = size / isize;
    var w = array<f32, 4>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    var off = array<vec2<f32>, 4>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
    );
    let hi = vec2<i32>(isize) - vec2<i32>(1);
    var added = vec3<f32>(0.0);
    var back = vec3<f32>(0.0);
    var w_back = 0.0;
    var tv_seen = false;
    for (var k = 0; k < 4; k++) {
        let kk = clamp(vec2<i32>(t0 + off[k]), vec2<i32>(0), hi);
        // Le centre de ce pixel du monde, en pixels de l'écran.
        let c = (vec2<f32>(kk) + vec2<f32>(0.5)) * scale;
        let qk = nat_q(s, c);
        let col = textureLoad(world_color, kk, 0).rgb;
        let mv = textureLoad(world_motion, kk, 0).xy;
        let tv = qk.z > 0.0 && mv.y < -10000.0 && nat_in(qk.xy / qk.z, 1e-3);
        if tv {
            tv_seen = true;
            // Ce qui s'est ajouté sur la télé après elle, à ce pixel du monde (lissage des
            // boutons à la taille d'un pixel du monde).
            added += w[k] * (col - nat_color(s, qk.xy / qk.z, nat_fw(s, qk) * scale));
        } else {
            let dep = textureLoad(world_depth, kk, 0);
            if inside && dep > dot(s.plane.xyz, vec3<f32>(c, 1.0)) * 1.002 + 1e-7 {
                // Quelque chose devant la télé : l'image agrandie reste.
                discard;
            }
            back += w[k] * col;
            w_back += w[k];
        }
    }
    if inside {
        let c = nat_keep_hue(nat_color(s, uv, nat_fw(s, q)) + added);
        return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
    }
    // Autour : le fond seul, s'il y avait de la télé dans le mélange.
    if !tv_seen || w_back < 0.05 {
        discard;
    }
    let c = nat_keep_hue(back / w_back);
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
