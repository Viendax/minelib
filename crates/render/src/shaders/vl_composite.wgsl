// Minelib — lumière volumétrique (demi- ou quart de résolution) ajoutée à l'image du monde
// en pleine résolution. Chaque pixel de l'image volumétrique a deux couches (jusqu'à la surface
// la plus proche et jusqu'à la plus lointaine des pixels qu'il couvre, avec leurs profondeurs).
// Chaque pixel du monde prend, chez les quatre voisins, la couche qui est à sa propre distance,
// pondérée par la place du voisin et par l'accord des profondeurs : les rayons ne bavent pas
// d'un objet proche sur le fond (ni l'inverse), et passent par les trous d'un feuillage.
// (v223) Entre la marche et la recomposition, `fs_temporal` reprend l'image des lumières
// posées d'une image à l'autre (elle reste lisse quand on tourne), et lisse celle des
// lumières portées.

// Recomposition : l'image finale des rayons ; reprise (`fs_temporal`) : la marche des
// lumières posées.
@group(0) @binding(0) var vl_tex: texture_2d<u32>;
@group(0) @binding(1) var full_depth: texture_depth_2d;
// Cases d'écran éclairées (rectangles en NDC) : seulement là qu'il peut y avoir des rayons
// (ailleurs, la recomposition n'ajoutait que des zéros). La marche a rempli ces cases,
// élargies de quelques pixels : les voisins lus ici en font partie.
@group(0) @binding(2) var<storage, read> lit_rects: array<vec4<f32>>;
// (v223) Reprise : la marche des lumières portées, et l'image des lumières posées de
// l'image précédente (historique).
@group(0) @binding(3) var vl_carried: texture_2d<u32>;
@group(0) @binding(4) var vl_hist: texture_2d<u32>;

/// (v223) Même structure que dans volumetric.wgsl.
struct VlFrame {
    cur_rel: mat4x4<f32>,
    prev_rel: mat4x4<f32>,
    delta: vec4<f32>,
    margin: vec4<f32>,
    size: vec4<f32>,
    jitter: vec4<f32>,
    // (v251) x = lumières posées à rayons dans `lights` (au plus 16 ; 8 avant la v406), y =
    // demi-longueur la plus grande du lissage le long des droites épipolaires (pixels des rayons).
    // (v443) w = part du pré-lissage (`fs_prebox`) déjà faite sur l'image lue par la reprise
    // (0 : aucune, l'image de la marche telle quelle).
    epi: vec4<f32>,
    // (v251) Deux vec4 par lumière : position depuis la caméra et portée ; force (x), et (v406)
    // pour un projecteur son axe plié (yz, `vl_oct_decode`) et le cosinus du demi-angle de son
    // cône (w ; 2 : pas de cône).
    lights: array<vec4<f32>, 32>,
};
@group(0) @binding(5) var<uniform> vf: VlFrame;

@vertex
fn vs_tiles(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    // Coins (0,0) (1,0) (0,1) (0,1) (1,0) (1,1) : bits de x = 110010, de y = 101100.
    let r = lit_rects[ii];
    let cx = f32((50u >> vi) & 1u);
    let cy = f32((44u >> vi) & 1u);
    return vec4<f32>(mix(r.x, r.z, cx), mix(r.y, r.w, cy), 0.0, 1.0);
}

/// Un voisin : lumière jusqu'à sa surface la plus proche (`n`, profondeur `dn`) et jusqu'à la
/// plus lointaine (`f`, profondeur `df`). Profondeurs en Z inversé (∝ 1 / distance, 0 : ciel).
struct VlTap {
    n: vec3<f32>,
    dn: f32,
    f: vec3<f32>,
    df: f32,
};

fn vl_tap(i: vec2<i32>) -> VlTap {
    return vl_unpack(textureLoad(vl_tex, i, 0));
}

fn vl_unpack(v: vec4<u32>) -> VlTap {
    let a = unpack2x16float(v.x);
    let b = unpack2x16float(v.y);
    let c = unpack2x16float(v.z);
    let e = unpack2x16float(v.w);
    return VlTap(vec3<f32>(a, b.x), b.y, vec3<f32>(c, e.x), e.y);
}

/// Lumière d'un voisin pour un pixel de profondeur `d`, pondérée (rgb × poids, poids) : sa
/// couche proche si le pixel est devant sa surface la plus proche (ou dessus), la lointaine
/// s'il est derrière la plus lointaine (ou dessus), entre les deux selon la distance. Poids :
/// place (bilinéaire `b`) et écart relatif de la distance hors de l'intervalle du voisin.
fn vl_pick(s: VlTap, d: f32, b: f32) -> vec4<f32> {
    var e: vec3<f32>;
    var dz = 0.0;
    if d >= s.dn {
        e = s.n;
        dz = (d - s.dn) / max(d, 1e-6);
    } else if d <= s.df {
        e = s.f;
        dz = (s.df - d) / max(s.df, 1e-6);
    } else {
        // Entre les deux surfaces : part de la distance (1 / profondeur) parcourue de la
        // proche à la lointaine.
        let k = (s.dn - d) * s.df / max(d * (s.dn - s.df), 1e-12);
        e = mix(s.n, s.f, clamp(k, 0.0, 1.0));
    }
    let w = b * exp(-dz * 24.0) + 1e-5 * b;
    return vec4<f32>(e * w, w);
}

/// (v215) Tout l'écran de l'image volumétrique, en un triangle.
@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn vl_pack(n: vec3<f32>, dn: f32, f: vec3<f32>, df: f32) -> vec4<u32> {
    return vec4<u32>(
        pack2x16float(n.rg),
        pack2x16float(vec2<f32>(n.b, dn)),
        pack2x16float(f.rg),
        pack2x16float(vec2<f32>(f.b, df)),
    );
}

/// (v223) Pixel des rayons (marge comprise) sur l'écran ?
fn vl_on_screen(c: vec2<i32>) -> bool {
    let k = max(vf.margin.z, 1.0);
    let cell = c - vec2<i32>(vf.margin.xy);
    let on_w = vec2<i32>(ceil(vf.size.xy / k));
    return all(cell >= vec2<i32>(0)) && all(cell < on_w);
}

/// (v223) Direction (non normée, profondeur de vue 1) du point `ndc` de l'écran, tirée des
/// lignes de la matrice comptée depuis la caméra (comme `dl_view_ray`).
fn vl_ray(m: mat4x4<f32>, ndc: vec2<f32>) -> vec3<f32> {
    let rx = vec3<f32>(m[0][0], m[1][0], m[2][0]);
    let ry = vec3<f32>(m[0][1], m[1][1], m[2][1]);
    let rw = vec3<f32>(m[0][3], m[1][3], m[2][3]);
    let d = cross(rx - ndc.x * rw, ry - ndc.y * rw);
    return d / dot(rw, d);
}

/// (v242) Point du rayon `ray` à la profondeur `z` (Z inversé ; 0 : à l'infini, la seule
/// direction), dans l'image précédente (coordonnées de coupe).
fn vl_prev_clip(ray: vec3<f32>, z: f32) -> vec4<f32> {
    let near_plane = vf.cur_rel[3][2];
    if z > 0.0 {
        return vf.prev_rel * vec4<f32>(ray * (near_plane / z) + vf.delta.xyz, 1.0);
    }
    return vf.prev_rel * vec4<f32>(ray, 0.0);
}

/// (v223) Lumière d'une couche à la profondeur `z` (Z inversé, 0 : ciel) le long de `ray`,
/// dans l'image précédente : (rgb × poids, poids). Le point est ramené à la caméra d'avant
/// (exact quand on ne fait que tourner), puis lu chez ses quatre voisins de l'historique,
/// pondérés par la place et l'accord de leur profondeur avec celle qu'il avait alors.
/// (v242) Lue là où était la lumière reçue (`zl`, sa distance moyenne ; 0 : celle de la
/// surface) : en se déplaçant, les rayons d'une lumière à 10 blocs devant un mur à 50 ne
/// glissent plus à la vitesse du mur (« la lumière des projecteurs ne va pas à la même
/// vitesse que les blocs quand je me déplace »). L'accord des profondeurs reste celui de la
/// surface.
fn vl_history(ray: vec3<f32>, z: f32, zl: f32, far: bool) -> vec4<f32> {
    let pc = vl_prev_clip(ray, select(z, zl, zl > 0.0));
    let ps = vl_prev_clip(ray, z);
    if pc.w <= 1e-6 || ps.w <= 1e-6 {
        return vec4<f32>(0.0);
    }
    let ndc = pc.xy / pc.w;
    let expect = max(ps.z / ps.w, 0.0);
    let k = max(vf.margin.z, 1.0);
    let p = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * vf.size.xy / k + vf.margin.xy - 0.5;
    let i0 = vec2<i32>(floor(p));
    let fw = p - floor(p);
    let hd = vec2<i32>(textureDimensions(vl_hist));
    var acc = vec4<f32>(0.0);
    for (var j = 0; j < 4; j++) {
        let o = vec2<i32>(j & 1, j >> 1);
        let q = i0 + o;
        if any(q < vec2<i32>(0)) || any(q >= hd) {
            continue;
        }
        let b = select(1.0 - fw.x, fw.x, o.x == 1) * select(1.0 - fw.y, fw.y, o.y == 1);
        let h = vl_unpack(textureLoad(vl_hist, q, 0));
        let hz = select(h.dn, h.df, far);
        let dz = abs(hz - expect) / max(max(hz, expect), 1e-6);
        let w = b * exp(-dz * 24.0);
        acc += vec4<f32>(select(h.n, h.f, far) * w, w);
    }
    return acc;
}

/// (v223) Marge pas marchée à cette image : l'historique gardé tel quel, ramené à cette
/// caméra par la seule direction (exact en tournant), lu chez ses quatre voisins (place
/// seulement), profondeurs du plus proche. `w` : part lue dans l'historique.
fn vl_keep(ray: vec3<f32>) -> VlTap {
    var out = VlTap(vec3<f32>(0.0), 0.0, vec3<f32>(0.0), 0.0);
    let pc = vf.prev_rel * vec4<f32>(ray, 0.0);
    if pc.w <= 1e-6 {
        return out;
    }
    let ndc = pc.xy / pc.w;
    let k = max(vf.margin.z, 1.0);
    let p = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * vf.size.xy / k + vf.margin.xy - 0.5;
    let i0 = vec2<i32>(floor(p));
    let fw = p - floor(p);
    let hd = vec2<i32>(textureDimensions(vl_hist));
    var wsum = 0.0;
    var best = -1.0;
    for (var j = 0; j < 4; j++) {
        let o = vec2<i32>(j & 1, j >> 1);
        let q = i0 + o;
        if any(q < vec2<i32>(0)) || any(q >= hd) {
            continue;
        }
        let b = select(1.0 - fw.x, fw.x, o.x == 1) * select(1.0 - fw.y, fw.y, o.y == 1);
        let h = vl_unpack(textureLoad(vl_hist, q, 0));
        // (v263) Un texel qui n'avait déjà rien (profondeurs négatives) ne compte pas.
        if h.dn < 0.0 {
            continue;
        }
        out.n += h.n * b;
        out.f += h.f * b;
        wsum += b;
        if b > best {
            best = b;
            out.dn = h.dn;
            out.df = h.df;
        }
    }
    out.n /= max(wsum, 1e-6);
    out.f /= max(wsum, 1e-6);
    // (v263) Rien de l'image d'avant à cet endroit (la caméra a tourné plus vite que la marge
    // n'en couvre) : pas une lumière nulle gardée comme si elle était vraie, mais pas
    // d'historique (profondeurs négatives : aucun accord dans `vl_history`). Avant, ces trous
    // gardés noirs entraient à l'écran et y restaient des bandes sombres pendant des images
    // (« si je bouge vite ma caméra » : stries verticales au bord de l'écran).
    if wsum <= 0.0 {
        out.dn = -1.0;
        out.df = -1.0;
    }
    return out;
}

/// (v251) Lumière posée qui compte le plus le long du regard `ray` (surface à la profondeur `z`,
/// Z inversé) : son indice dans `vf.lights`, ou −1 (aucune ne l'éclaire avant la surface).
///
/// (v399) « La pointe d'un projecteur n'est plus placée au bon endroit en la comparant avec la
/// position réelle quand j'arrête de bouger » : chaque lumière comptait pour sa force × sa
/// portée × (1 − b / portée)³ (b : distance du regard à elle). Sa Lumière 1 (une lumière
/// ponctuelle de portée 64, à 40 blocs) l'emportait ainsi huit fois sur son Projecteur 2 jusque
/// sur la pointe de celui-ci : ses rayons y étaient lissés le long des droites de la Lumière 1,
/// en travers de leurs bords, sur 8 pixels des rayons de chaque côté (une pente douce de 40 à 55
/// pixels au bord du faisceau, la pointe étalée sur le côté, plus encore une fois arrêté : la
/// nouvelle image, alors seule, a pris tout le lissage). Maintenant, ce que chaque lumière
/// diffuse vers l'œil le long du regard, à peu près : sa force, sa baisse avec la distance, et
/// l'intégrale de 1 / (b² + t²) sur la part du regard dans sa sphère (devant la surface) — près
/// de sa pointe, une lumière l'emporte sur toute autre plus loin du regard.
///
/// (v419) Et la suivante, avec sa part (son poids sur celui de la première) : là où deux comptent
/// presque autant, leurs faisceaux sont mêlés (`vl_mix_half`).
fn vl_main_light(ray: vec3<f32>, z: f32) -> VlMain {
    var m = VlMain(-1, -1, 0.0);
    let n = u32(vf.epi.x);
    if n == 0u {
        return m;
    }
    let len = length(ray);
    let d = ray / max(len, 1e-6);
    // Distance de la surface le long du regard (ciel : sans fin).
    let t_surf = select(1e9, len * vf.cur_rel[3][2] / z, z > 0.0);
    var best = 0.0;
    var next = 0.0;
    for (var i = 0u; i < 16u; i++) {
        if i >= n {
            break;
        }
        let a = vf.lights[2u * i];
        let li = vf.lights[2u * i + 1u];
        let strength = li.x;
        let t0 = dot(a.xyz, d);
        let b2 = max(dot(a.xyz, a.xyz) - t0 * t0, 0.0);
        let r = max(a.w, 1e-3);
        if b2 >= r * r {
            continue;
        }
        // Le regard passe dans sa sphère, devant la surface : ce qu'elle y diffuse vers l'œil
        // (v399, voir plus haut).
        let h = sqrt(r * r - b2);
        let ta = max(t0 - h, 0.0);
        let tb = min(t0 + h, t_surf);
        if tb <= ta {
            continue;
        }
        var w = vl_main_weight(strength, r, sqrt(b2), ta - t0, tb - t0);
        // (v406) Un projecteur : ce qu'il diffuse dans son cône (`vl_cone_weight`) ; hors de son
        // cône, il ne compte plus que près de sa pointe (jusqu'à un bloc et demi environ, v399),
        // plus à 10 blocs d'elle (une lyre large et forte l'emportait ainsi dans le faisceau d'une
        // voisine). Sa force connue a été multipliée par la part du ciel qu'il éclaire.
        if li.w < 1.5 {
            let full = strength / max(0.5 * (1.0 - li.w), 1e-6);
            let tip = 1.0 / (1.0 + b2 / (VL_TIP * VL_TIP));
            w = max(w * tip, vl_cone_weight(full, r, a.xyz, d, vl_oct_decode(li.yz), li.w, ta, tb, t0, sqrt(b2)));
        }
        if w > best {
            next = best;
            m.second = m.best;
            best = w;
            m.best = i32(i);
        } else if w > next {
            next = w;
            m.second = i32(i);
        }
    }
    m.share = select(0.0, next / best, best > 0.0);
    return m;
}

/// (v419) La lumière qui guide le lissage d'un pixel (`best`, −1 : aucune), la suivante
/// (`second`, −1 : aucune) et sa part (`share`, de 0 à 1).
struct VlMain {
    best: i32,
    second: i32,
    share: f32,
};

/// (v419) Part de la deuxième lumière, et écart de leurs droites (1 − |cos|), où le lissage
/// commence à se raccourcir et où il est le plus court ; la demi-longueur qui reste au plus
/// court (pixels des rayons). Le même calcul dans lights.rs (`vl_mix_half`) pour les essais.
const VL_MIX_SHARE_LO: f32 = 0.05;
const VL_MIX_SHARE_HI: f32 = 0.4;
const VL_MIX_CROSS_LO: f32 = 0.01;
const VL_MIX_CROSS_HI: f32 = 0.06;
const VL_MIX_FLOOR: f32 = 2.0;

/// (v419) Demi-longueur du lissage du pixel `p` le long de la droite `ep` de la première lumière
/// de `m`. « Le projecteur à droite […] et ça bave aussi. Avec les deux mélangés, c'est plus très
/// lisse » (Viendax, 30 novembre, 0 h 25) : là où deux faisceaux se mêlent (la deuxième lumière
/// compte presque autant) et que leurs droites se croisent, lisser le long des droites de l'une
/// étale l'autre en travers de ses bords, jusqu'à 8 pixels des rayons de chaque côté. Le lissage
/// y est raccourci, jusqu'à `VL_MIX_FLOOR` (un peu plus de grain, plus de bavure).
fn vl_mix_half(m: VlMain, ep: vec3<f32>, p: vec2<f32>) -> f32 {
    if m.second < 0 || ep.z < 1.0 {
        return ep.z;
    }
    let e2 = vl_epipolar(m.second, p);
    let cross = 1.0 - abs(dot(ep.xy, e2.xy));
    let mixed = smoothstep(VL_MIX_SHARE_LO, VL_MIX_SHARE_HI, m.share)
        * smoothstep(VL_MIX_CROSS_LO, VL_MIX_CROSS_HI, cross);
    return max(ep.z * (1.0 - mixed), min(ep.z, VL_MIX_FLOOR));
}

/// (v406) Distance au sommet d'un projecteur (blocs) où, hors de son cône, il ne compte plus que
/// pour moitié (`VL_TIP` de lights.rs).
const VL_TIP: f32 = 1.5;

/// (v406) Direction dépliée de ses deux nombres (octaèdre, `vl_oct` de lights.rs).
fn vl_oct_decode(e: vec2<f32>) -> vec3<f32> {
    var n = vec3<f32>(e.x, e.y, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

/// (v406) Ce que diffuse vers l'œil, à peu près, un projecteur, pour le choix de la lumière le
/// long des droites de laquelle les rayons d'un pixel sont lissés. « La projection de lumière tout
/// à droite : les rayons ne se suivent pas de la même manière jusqu'au bout » (29/11 ; une lyre
/// étroite qui éclaire vers le bas : près d'elle, un faisceau fin et net ; plus bas, une colonne
/// large et floue). Chaque lumière comptait (v399) comme si elle éclairait tout autour d'elle, et
/// la force d'un projecteur y était multipliée par la part du ciel qu'il éclaire (un cône de 11° :
/// divisée par 400 environ) : dans son propre faisceau, une autre lumière l'emportait (une voisine
/// de la poutre, un projecteur dans lequel le regard passe), et le faisceau y était lissé le long
/// des droites de celle-ci, en travers de ses bords : près de la poutre, peu (le lissage s'arrête à
/// mi-chemin du point de l'écran de cette lumière, tout proche), plus bas, sur 8 pixels des rayons
/// de chaque côté. Maintenant, la part du regard (de `s0` à `s1` blocs de la caméra) dans le cône
/// (sommet `p` depuis la caméra, axe `ax`, cosinus du demi-angle `cs`), avec la baisse de la portée
/// `r` au point de cette part le plus proche de lui ; le regard passe au plus près de son sommet à
/// `t0` blocs de la caméra, à `b` blocs de lui. Un faisceau étroit à l'écran (moins large que la
/// demi-longueur du lissage), de toute sa force `st` : lisser le long d'autres droites y abîme ses
/// bords et tord ses traînées. Plus large ou plus loin de son bord, d'autant moins (le carré de
/// chaque rapport : ses bords sont plus doux, le lissage ne les atteint plus), jusqu'à sa force
/// connue (comme avant, au fond d'un faisceau large). Ainsi une lyre étroite guide tout son
/// faisceau, même là où il passe dans un autre, plus large et plus fort. Le même calcul que `vl_cone_weight` de
/// lights.rs (essais).
fn vl_cone_weight(st: f32, r: f32, p: vec3<f32>, d: vec3<f32>, ax: vec3<f32>, cs: f32, s0: f32, s1: f32, t0: f32, b: f32) -> f32 {
    // Bords du cône le long du regard, comptés depuis son point le plus proche du sommet
    // (s = t0 + t ; q, du point au sommet, de longueur b) : (da t − qa)² = cs² (t² + b²) —
    // des nombres petits, sans la perte de précision d'un regard qui frôle le cône.
    let da = dot(d, ax);
    let qa = dot(p - d * t0, ax);
    let c2 = cs * cs;
    let al = da * da - c2;
    // (v431) Sans tableau lu à un indice variable (DXC le gardait en mémoire, comme celui de
    // l'anticrénelage en v430) : les deux racines, puis les bouts des (au plus trois) morceaux
    // un à un. Mêmes valeurs, mêmes calculs, dans le même ordre.
    var root0 = -1e30;
    var root1 = -1e30;
    let disc = qa * qa + b * b * al;
    if disc > 0.0 {
        let h = da * qa + select(-1.0, 1.0, da * qa >= 0.0) * cs * sqrt(disc);
        if abs(al) > 1e-6 && abs(h) > 1e-9 {
            root0 = h / al;
            root1 = (qa * qa - c2 * b * b) / h;
        } else if abs(da * qa) > 1e-9 {
            // Regard parallèle au bord du cône : une seule racine.
            root0 = (qa * qa - c2 * b * b) / (2.0 * da * qa);
        }
    }
    let lo = t0 + min(root0, root1);
    let hi = t0 + max(root0, root1);
    // Les morceaux : de `s0` à `e1`, puis de `e1` à `e2`, puis de `e2` à `s1` (les bords du cône
    // entre `s0` et `s1`, dans l'ordre).
    let in_lo = lo > s0 && lo < s1;
    let in_hi = hi > s0 && hi < s1 && hi > lo;
    let e1 = select(select(s1, hi, in_hi), lo, in_lo);
    let e2 = select(s1, hi, in_lo && in_hi);
    let bb = max(b, 1e-3);
    var w = 0.0;
    w = vl_cone_add(w, st, r, p, d, ax, cs, s0, e1, t0, b, bb);
    if in_lo || in_hi {
        w = vl_cone_add(w, st, r, p, d, ax, cs, e1, e2, t0, b, bb);
    }
    if in_lo && in_hi {
        w = vl_cone_add(w, st, r, p, d, ax, cs, e2, s1, t0, b, bb);
    }
    return w;
}

/// (v431) `w` et le morceau `a` … `c` du regard pour `vl_cone_weight` (rien de plus s'il est vide
/// ou hors du cône). La somme dans la même expression que le reste, comme avant dans la boucle :
/// le compilateur y fait les mêmes opérations (sinon, au dernier bit près).
fn vl_cone_add(w: f32, st: f32, r: f32, p: vec3<f32>, d: vec3<f32>, ax: vec3<f32>, cs: f32, a: f32, c: f32, t0: f32, b: f32, bb: f32) -> f32 {
    if c <= a {
        return w;
    }
    // Dans le cône : le milieu du morceau y est (dans le bon sens de l'axe).
    let m = 0.5 * (a + c);
    let v = d * m - p;
    let along = dot(v, ax);
    if along < cs * length(v) {
        return w;
    }
    let near = clamp(t0, a, c) - t0;
    let f = max(1.0 - sqrt(b * b + near * near) / r, 0.0);
    // Vus de la caméra (pixels des rayons) : son bord le plus proche (rayon du faisceau là,
    // moins la distance à son axe) et sa largeur (son rayon), contre la demi-longueur du
    // lissage.
    let radius = along * sqrt(max(1.0 - cs * cs, 0.0)) / max(cs, 1e-3);
    let px = vf.epi.z / max(m, 0.05);
    let half = max(vf.epi.y, 1.0);
    let near_edge = min(1.0, half / max((radius - length(v - ax * along)) * px, 1e-3));
    let narrow = min(1.0, half / max(radius * px, 1e-3));
    let part = max(near_edge * near_edge * narrow * narrow, 0.5 * (1.0 - cs));
    return w + st * f * f * (atan((c - t0) / bb) - atan((a - t0) / bb)) / bb * part;
}

/// (v399) Ce que diffuse vers l'œil, à peu près, une lumière de force `strength` et de portée
/// `r` que le regard passe à `b` blocs, de `a` à `c` autour de son point le plus proche d'elle :
/// la force, la baisse avec la distance en ce point, et l'intégrale de 1 / (b² + t²) de `a` à `c`.
/// Le même calcul que `vl_main_weight` de lights.rs (essais).
fn vl_main_weight(strength: f32, r: f32, b: f32, a: f32, c: f32) -> f32 {
    let bb = max(b, 1e-3);
    let k = max(1.0 - bb / r, 0.0);
    return strength * k * k * (atan(c / bb) - atan(a / bb)) / bb;
}

/// (v251) Droite épipolaire du pixel `p` (pixels des rayons, centre à l'entier) : celle qui va
/// au point de l'écran de la lumière posée `bi` (`vl_main_light` : celle qui compte le plus le
/// long de son regard). Les ombres d'une lumière sont faites de ses rayons (des droites qui
/// passent par elle) : vues de la caméra, ce sont des droites de l'écran qui passent toutes par
/// son point de l'écran. La lumière diffusée change donc doucement le long de ces droites, et
/// d'un coup en travers (les bords des faisceaux). Rend la direction de la droite (unitaire) et
/// la demi-longueur du lissage (0 : aucun ; la moitié de la distance au point de la lumière au
/// plus, pour ne pas mêler les faisceaux qui s'y croisent).
fn vl_epipolar(bi: i32, p: vec2<f32>) -> vec3<f32> {
    if bi < 0 {
        return vec3<f32>(0.0);
    }
    // Son point de l'écran, en coordonnées homogènes de pixels des rayons : aussi quand elle est
    // derrière la caméra (les mêmes droites), ou dans le plan de la caméra (w nul : droites
    // parallèles).
    let e = vf.cur_rel * vec4<f32>(vf.lights[2u * u32(bi)].xyz, 1.0);
    let k = max(vf.margin.z, 1.0);
    let sz = vf.size.xy / k;
    let ex = (0.5 * e.x + 0.5 * e.w) * sz.x + (vf.margin.x - 0.5) * e.w;
    let ey = (0.5 * e.w - 0.5 * e.y) * sz.y + (vf.margin.y - 0.5) * e.w;
    let dir = vec2<f32>(ex - p.x * e.w, ey - p.y * e.w);
    let dl = length(dir);
    if dl < 1e-6 {
        return vec3<f32>(0.0);
    }
    let dist = select(1e9, dl / abs(e.w), abs(e.w) > 1e-6);
    return vec3<f32>(dir / dl, min(vf.epi.y, 0.5 * dist));
}

/// (v251) Moyenne et variance (pondérées) d'une couche le long de la droite épipolaire.
struct VlLine {
    n: vec3<f32>,
    n_var: vec3<f32>,
    f: vec3<f32>,
    f_var: vec3<f32>,
};

/// (v443) La couche proche d'un objet fin (une poutre de scène, un grillage, une branche devant
/// le ciel), lissée chez des voisins dont presque aucun n'a cette surface (`wn` petit devant
/// `wf`, les poids de la couche proche et de la lointaine) : il n'en restait que deux ou trois,
/// et le grain de la marche y passait tel quel. « Quand je bouge ma souris ou que je me déplace
/// il y a du bruit sur la scène derrière » (Viendax, 5 décembre) : des points sombres ou clairs
/// sur la poutre, dès que l'image d'avant ne se reprend plus (un objet fin change de pixel des
/// rayons à chaque image qui bouge).
///
/// La lumière jusqu'à la surface proche est une part de la lumière jusqu'à la lointaine, le
/// long du même regard. Cette part se lit chez les rares voisins qui ont la surface (`n` sur
/// `far_n` : leur couche proche sur leur couche lointaine, les mêmes pas de la même marche, dont
/// le grain s'annule en grande partie) ; la couche lointaine, elle, est lissée chez tous
/// (`f`). Une lumière devant la poutre : la part vaut 1, la poutre reçoit exactement les rayons
/// du fond ; derrière : 0. Là où la couche proche a autant de voisins que la lointaine (un mur,
/// un sol, le bord d'un gros objet), rien ne change.
fn vl_thin(n: vec3<f32>, far_n: vec3<f32>, f: vec3<f32>, wn: f32, wf: f32) -> vec3<f32> {
    let thin = 1.0 - smoothstep(0.3, 0.6, wn / max(wf, 1e-6));
    if thin <= 0.0 {
        return n;
    }
    let share = clamp(n / max(far_n, vec3<f32>(1e-6)), vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(n, f * share, thin);
}

/// (v251) Lissage le long de la droite épipolaire `ep` (direction, demi-longueur) du pixel `c`
/// de l'image des rayons qu'on vient de marcher : pas d'un pixel, gaussien, chaque couche
/// pondérée par l'accord de sa profondeur avec celle du pixel (pas de mélange d'un objet proche
/// et du fond). La moyenne remplace le pixel ; la variance borne l'historique.
fn vl_line(c: vec2<i32>, s: VlTap, ep: vec3<f32>, margin_now: bool) -> VlLine {
    let hd = vec2<i32>(textureDimensions(vl_tex));
    let taps = i32(ceil(ep.z));
    let inv_2s2 = 2.0 / max(ep.z * ep.z, 1.0);
    var wn = 0.0;
    var wf = 0.0;
    var sn = vec3<f32>(0.0);
    var sf = vec3<f32>(0.0);
    var qn = vec3<f32>(0.0);
    var qf = vec3<f32>(0.0);
    // (v443) La couche lointaine des voisins de la couche proche (`vl_thin`).
    var sfn = vec3<f32>(0.0);
    for (var j = -8; j <= 8; j++) {
        if abs(j) > taps {
            continue;
        }
        let at = vec2<f32>(c) + ep.xy * f32(j);
        let qi = clamp(vec2<i32>(floor(at + 0.5)), vec2<i32>(0), hd - 1);
        if !margin_now && !vl_on_screen(qi) {
            continue;
        }
        let q = vl_tap(qi);
        let g = exp(-f32(j * j) * inv_2s2);
        let an = g * exp(-abs(q.dn - s.dn) / max(max(q.dn, s.dn), 1e-6) * 24.0);
        let af = g * exp(-abs(q.df - s.df) / max(max(q.df, s.df), 1e-6) * 24.0);
        wn += an;
        wf += af;
        sn += q.n * an;
        sf += q.f * af;
        qn += q.n * q.n * an;
        qf += q.f * q.f * af;
        sfn += q.f * an;
    }
    let mf = sf / max(wf, 1e-6);
    let mn = vl_thin(sn / max(wn, 1e-6), sfn / max(wn, 1e-6), mf, wn, wf);
    return VlLine(
        mn,
        max(qn / max(wn, 1e-6) - (sn / max(wn, 1e-6)) * (sn / max(wn, 1e-6)), vec3<f32>(0.0)),
        mf,
        max(qf / max(wf, 1e-6) - mf * mf, vec3<f32>(0.0)),
    );
}

/// (v223) Sortie de la reprise : l'historique de l'image suivante (lumières posées) et
/// l'image que lit la recomposition (posées + portées).
struct TemporalOut {
    @location(0) hist: vec4<u32>,
    @location(1) combined: vec4<u32>,
};

/// (v223) Rayons repris d'une image à l'autre (« quand on bouge la souris, ça pixelise
/// encore un peu ») :
/// - lumières posées : l'image précédente, ramenée à la caméra d'aujourd'hui (exact en
///   tournant), mêlée à la nouvelle (`vf.jitter.z` de nouveau à chaque image), bornée par les
///   voisins de la nouvelle (une lumière qui change ne laisse pas de traînée). L'échantillon
///   de la marche bouge dans son carré à chaque image : repris, il donne l'image de tout le
///   carré. Là où l'image d'avant ne dit rien (premier coup d'œil, objet qui découvre le
///   fond), le lissage de la v215 (moyenne 3 × 3 pondérée par les profondeurs) ;
/// - lumières portées (elles bougent avec la caméra) : lissées seulement, comme avant ;
/// - la marge hors de l'écran, marchée une image sur deux : gardée telle quelle entre deux.
@fragment
fn fs_temporal(@builtin(position) frag: vec4<f32>) -> TemporalOut {
    let hd = vec2<i32>(textureDimensions(vl_tex));
    let c = vec2<i32>(floor(frag.xy));
    let margin_now = vf.margin.w > 0.5;
    let fresh = margin_now || vl_on_screen(c);
    // Direction du centre du pixel (sans le décalage de la marche).
    let k = max(vf.margin.z, 1.0);
    let mid = (vec2<f32>(c) - vf.margin.xy + 0.5) * k;
    let uv = mid / max(vf.size.xy, vec2<f32>(1.0));
    let ray = vl_ray(vf.cur_rel, vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0));
    var o: TemporalOut;
    if !fresh {
        // Marge pas marchée à cette image : gardée telle quelle (rien sans historique).
        // (v263) Sans historique : rien de gardé (profondeurs négatives, voir `vl_keep`).
        var kept = VlTap(vec3<f32>(0.0), -1.0, vec3<f32>(0.0), -1.0);
        if vf.delta.w > 0.5 {
            kept = vl_keep(ray);
        }
        o.hist = vl_pack(kept.n, kept.dn, kept.f, kept.df);
        o.combined = o.hist;
        return o;
    }
    let s = vl_tap(c);
    // (v242) Distances moyennes de la lumière reçue (profondeurs de l'image des portées).
    let cd = vl_unpack(textureLoad(vl_carried, c, 0));
    var near = vec4<f32>(0.0);
    var far = vec4<f32>(0.0);
    var near_d = vec4<f32>(0.0);
    var far_d = vec4<f32>(0.0);
    var n_lo = vec3<f32>(1e9);
    var n_hi = vec3<f32>(0.0);
    var f_lo = vec3<f32>(1e9);
    var f_hi = vec3<f32>(0.0);
    // (v371) Les neuf voisins à parts égales (voir `fresh_n`, plus bas).
    var box_n = vec4<f32>(0.0);
    var box_f = vec4<f32>(0.0);
    // (v443) La couche lointaine des voisins de la couche proche (`vl_thin`).
    var near_far = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let qi = clamp(c + vec2<i32>(x, y), vec2<i32>(0), hd - 1);
            // Pixel de la marge pas marché à cette image : rien à lire.
            if !margin_now && !vl_on_screen(qi) {
                continue;
            }
            let q = vl_tap(qi);
            let qd = vl_unpack(textureLoad(vl_carried, qi, 0));
            let b = f32((2 - abs(x)) * (2 - abs(y)));
            let an = exp(-abs(q.dn - s.dn) / max(max(q.dn, s.dn), 1e-6) * 24.0);
            let af = exp(-abs(q.df - s.df) / max(max(q.df, s.df), 1e-6) * 24.0);
            near += vec4<f32>(q.n * b * an, b * an);
            far += vec4<f32>(q.f * b * af, b * af);
            near_far += q.f * b * an;
            box_n += vec4<f32>(q.n * an, an);
            box_f += vec4<f32>(q.f * af, af);
            near_d += vec4<f32>(qd.n * b * an, b * an);
            far_d += vec4<f32>(qd.f * b * af, b * af);
            if an > 0.5 {
                n_lo = min(n_lo, q.n);
                n_hi = max(n_hi, q.n);
            }
            if af > 0.5 {
                f_lo = min(f_lo, q.f);
                f_hi = max(f_hi, q.f);
            }
        }
    }
    let sf = far.rgb / max(far.w, 1e-6);
    let sn = vl_thin(near.rgb / max(near.w, 1e-6), near_far / max(near.w, 1e-6), sf, near.w, far.w);
    let sn_d = near_d.rgb / max(near_d.w, 1e-6);
    let sf_d = far_d.rgb / max(far_d.w, 1e-6);
    // Image précédente, ramenée à cette caméra.
    var hn = vec4<f32>(0.0);
    var hf = vec4<f32>(0.0);
    let main_n = vl_main_light(ray, s.dn);
    if vf.delta.w > 0.5 {
        // L'image d'avant est lue là où était la lumière reçue (v242), à sa distance mesurée
        // par la marche de ce pixel ; sans lumière reçue, à la distance de la surface.
        // (v380) « Les pointes des projecteurs ne sont plus bien placées depuis ta dernière
        // mise à jour, reviens en arrière sur ça » : la v371 prenait cette distance chez les
        // voisins, ou à la lumière qui compte le plus le long du regard, pour les pixels qui
        // n'en avaient pas reçu : retiré, comme avant la v371.
        hn = vl_history(ray, s.dn, cd.dn, false);
        hf = vl_history(ray, s.df, cd.df, true);
    }
    let a = clamp(vf.jitter.z, 0.02, 1.0);
    let kn = clamp(hn.w * 1.25 - 0.25, 0.0, 1.0);
    let kf = clamp(hf.w * 1.25 - 0.25, 0.0, 1.0);
    let hist_n = hn.rgb / max(hn.w, 1e-6);
    let hist_f = hf.rgb / max(hf.w, 1e-6);
    // Bornée par les voisins d'aujourd'hui (un peu élargis) : pas de traînée.
    let pad_n = (n_hi - n_lo) * 0.25 + vec3<f32>(1e-4);
    let pad_f = (f_hi - f_lo) * 0.25 + vec3<f32>(1e-4);
    var cur_n = s.n;
    var cur_f = s.f;
    var smooth_n = sn;
    var smooth_f = sf;
    var lo_n = n_lo - pad_n;
    var hi_n = n_hi + pad_n;
    var lo_f = f_lo - pad_f;
    var hi_f = f_hi + pad_f;
    // (v251) « Les rayons : quand je me déplace, ça doit être fluide ; quand je ne bouge pas, pas
    // bruité ; quand je bouge la souris non plus » : la nouvelle image est lissée le long de la
    // droite épipolaire de la lumière qui compte le plus ici (les faisceaux restent nets en
    // travers), et l'historique est borné par ce qu'elle y montre (moyenne ± 1,5 écart type) :
    // des rayons d'avant mal repris en se déplaçant ne restent pas à côté des nouveaux.
    var ep = vl_epipolar(main_n.best, vec2<f32>(c));
    // (v419) Raccourci là où deux faisceaux se mêlent en se croisant.
    ep.z = vl_mix_half(main_n, ep, vec2<f32>(c));
    if ep.z >= 1.0 {
        let line = vl_line(c, s, ep, margin_now);
        cur_n = line.n;
        cur_f = line.f;
        smooth_n = line.n;
        smooth_f = line.f;
        let en = 1.5 * sqrt(line.n_var) + vec3<f32>(1e-4) + line.n * 0.05;
        let ef = 1.5 * sqrt(line.f_var) + vec3<f32>(1e-4) + line.f * 0.05;
        // Et au moins ce que montrent les voisins 3 × 3 : au bord net d'un faisceau, la droite
        // le longe d'un seul côté ; bornée par elle seule, l'image d'avant perdait l'autre côté
        // que l'échantillon qui bouge avait vu, et le bord restait crénelé (marches de 4 pixels).
        lo_n = min(line.n - en, n_lo);
        hi_n = max(line.n + en, n_hi);
        lo_f = min(line.f - ef, f_lo);
        hi_f = max(line.f + ef, f_hi);
    }
    let cn = clamp(hist_n, lo_n, hi_n);
    let cf = clamp(hist_f, lo_f, hi_f);
    // (v263) « Quand je me déplace, il reste des artéfacts lumineux ou de la neige » : en se
    // déplaçant, la nouvelle image compte plus (`a` monte avec le chemin parcouru d'une image à
    // l'autre) ; son échantillon, qui bouge dans son carré à chaque image, y laissait du grain
    // (près de la lumière surtout, où la droite épipolaire est courte) et des bords de faisceaux
    // grumeleux. Sa part est alors aussi lissée en 3 × 3 (pondérée par les profondeurs),
    // d'autant plus que la caméra va vite. Immobile (`a` = `VL_NEW`), rien ne change :
    // l'échantillon qui bouge, repris image après image, garde le détail des faisceaux.
    //
    // Et la marge hors de l'écran (marchée une image sur deux, avec moitié moins de pas, et
    // reprise seulement quand elle l'est) : « si je bouge vite ma caméra », ce qu'elle a
    // préparé entre à l'écran en une ou deux images, avec son tramage encore visible (des
    // stries verticales, le tramage des pas variant surtout d'une colonne à l'autre). Elle
    // garde donc la part nouvelle lissée, comme en se déplaçant vite.
    let moving = select(smoothstep(0.1, 0.3, a), 1.0, !vl_on_screen(c));
    // (v371) Avec les neuf voisins à parts égales (avant : le milieu comptait pour un quart).
    // Le tramage des pas est fait pour ça (neuf décalages bien répartis dans tout carré de
    // 3 × 3) : la moyenne à parts égales l'efface, l'autre en laissait des stries le long des
    // faisceaux. L'anticrénelage ne lisse plus les rayons quand la caméra se déplace (taa.wgsl,
    // `light_share` : il les faisait traîner) : ils doivent être propres en sortant d'ici.
    let bn = box_n.rgb / max(box_n.w, 1e-6);
    let bf = box_f.rgb / max(box_f.w, 1e-6);
    // (v443) « Quand je bouge ma souris ou que je me déplace il y a du bruit […] ; la lumière
    // doit être lisse jusqu'à au moins la vitesse maximale de course + saut » : la part nouvelle
    // mêlait pour moitié la moyenne le long de la droite (sept voisins utiles) et pour moitié
    // celle des neuf voisins, l'une ou l'autre trop courte pour le grain de la marche (un rayon
    // qui traverse un feuillage ou une poutre touche ses faisceaux fins ou les manque : tout ou
    // rien, à 16 pas). Sa trame restait à l'écran dès que l'image d'avant ne comptait plus.
    // Maintenant les deux se suivent : l'image de la marche est d'abord moyennée sur neuf
    // voisins (`fs_prebox`, d'autant plus que la caméra va vite : `vf.epi.w`), puis lissée ici le
    // long de la droite, soit une soixantaine de voisins au lieu de sept ou neuf. La caméra
    // immobile et l'image d'avant bonne : rien ne change (pas de pré-lissage, `vf.epi.w` nul).
    let pre = vf.epi.w > 0.0;
    let fresh_n = select(mix(cur_n, 0.5 * (cur_n + bn), moving), cur_n, pre);
    let fresh_f = select(mix(cur_f, 0.5 * (cur_f + bf), moving), cur_f, pre);
    // Historique bon : la nouvelle valeur (son échantillon bouge à chaque image) ; sinon
    // lissée.
    let out_n = mix(smooth_n, mix(fresh_n, cn, 1.0 - a), kn);
    let out_f = mix(smooth_f, mix(fresh_f, cf, 1.0 - a), kf);
    o.hist = vl_pack(out_n, s.dn, out_f, s.df);
    o.combined = vl_pack(out_n + sn_d, s.dn, out_f + sf_d, s.df);
    return o;
}

/// (v443) Pré-lissage de l'image de la marche (lumières posées), avant la reprise, quand celle-ci
/// ne peut pas compter sur l'image d'avant (la caméra se déplace, une lumière à rayons vient de
/// changer, premier coup d'œil) : chaque couche moyennée à parts égales sur ses neuf voisins,
/// pondérés par l'accord des profondeurs comme partout ici (pas de mélange d'un objet proche et
/// du fond), pour la part `vf.epi.w` (toute dans la marge hors de l'écran, comme avant). Le
/// tramage des pas met neuf décalages bien répartis dans tout carré de 3 × 3 : leur moyenne vaut
/// neuf marches. La reprise lisse ensuite cette image le long des droites des lumières
/// (`fs_temporal`). Les profondeurs sont gardées telles quelles.
@fragment
fn fs_prebox(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<u32> {
    let hd = vec2<i32>(textureDimensions(vl_tex));
    let c = vec2<i32>(floor(frag.xy));
    let raw = textureLoad(vl_tex, c, 0);
    let margin_now = vf.margin.w > 0.5;
    let on = vl_on_screen(c);
    // Marge pas marchée à cette image : rien à lisser (la reprise garde son image d'avant).
    if !margin_now && !on {
        return raw;
    }
    let s = vl_unpack(raw);
    var box_n = vec4<f32>(0.0);
    var box_f = vec4<f32>(0.0);
    var near_far = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let qi = clamp(c + vec2<i32>(x, y), vec2<i32>(0), hd - 1);
            if !margin_now && !vl_on_screen(qi) {
                continue;
            }
            let q = vl_tap(qi);
            let an = exp(-abs(q.dn - s.dn) / max(max(q.dn, s.dn), 1e-6) * 24.0);
            let af = exp(-abs(q.df - s.df) / max(max(q.df, s.df), 1e-6) * 24.0);
            box_n += vec4<f32>(q.n * an, an);
            box_f += vec4<f32>(q.f * af, af);
            near_far += q.f * an;
        }
    }
    let bf = box_f.rgb / max(box_f.w, 1e-6);
    let bn = vl_thin(box_n.rgb / max(box_n.w, 1e-6), near_far / max(box_n.w, 1e-6), bf, box_n.w, box_f.w);
    let part = select(clamp(vf.epi.w, 0.0, 1.0), 1.0, !on);
    return vl_pack(mix(s.n, bn, part), s.dn, mix(s.f, bf, part), s.df);
}

@fragment
fn fs_composite(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let fd = vec2<i32>(textureDimensions(full_depth));
    let hd = vec2<i32>(textureDimensions(vl_tex));
    // Demi- ou quart de résolution (pixels du monde par pixel des rayons) ; (v223) l'image
    // des rayons déborde de l'écran de sa marge.
    let f = frag.xy / max(vf.margin.z, 1.0) - 0.5 + vf.margin.xy;
    let i0 = vec2<i32>(floor(f));
    let fw = f - floor(f);
    // Seulement la partie de l'écran (au bord, le pixel du bord, comme avant la marge).
    let lo = vec2<i32>(vf.margin.xy);
    let hi = min(lo + vec2<i32>(ceil(vf.size.xy / max(vf.margin.z, 1.0))), hd) - 1;
    let s00 = vl_tap(clamp(i0, lo, hi));
    let s10 = vl_tap(clamp(i0 + vec2<i32>(1, 0), lo, hi));
    let s01 = vl_tap(clamp(i0 + vec2<i32>(0, 1), lo, hi));
    let s11 = vl_tap(clamp(i0 + vec2<i32>(1, 1), lo, hi));
    // Aucun rayon chez les quatre voisins (hors des faisceaux) : rien à ajouter, quels que
    // soient les poids. Ni profondeur à lire, ni exponentielles.
    let m = max(max(max(s00.n, s10.n), max(s01.n, s11.n)), max(max(s00.f, s10.f), max(s01.f, s11.f)));
    if max(m.x, max(m.y, m.z)) <= 0.0 {
        return vec4<f32>(0.0);
    }
    let d = textureLoad(full_depth, clamp(vec2<i32>(floor(frag.xy)), vec2<i32>(0), fd - 1), 0);
    let acc = vl_pick(s00, d, (1.0 - fw.x) * (1.0 - fw.y))
        + vl_pick(s10, d, fw.x * (1.0 - fw.y))
        + vl_pick(s01, d, (1.0 - fw.x) * fw.y)
        + vl_pick(s11, d, fw.x * fw.y);
    // (v371) L'alpha : la marque de la lumière sans profondeur (voir `light_mark`, bolt.wgsl ;
    // `taa::LIGHT_LAYER` garde la plus grande). Sans rayons ici (plus haut) : 0, rien de marqué.
    let rays = acc.rgb / max(acc.w, 1e-6);
    return vec4<f32>(rays, 1.0 + max(rays.r, max(rays.g, rays.b)));
}
