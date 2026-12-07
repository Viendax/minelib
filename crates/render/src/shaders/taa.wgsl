// Minelib — anticrénelage temporel (TAA), écrit pour Minelib.
//
// Chaque image est rendue avec un décalage sous-pixel différent. On garde une image
// « historique » : pour chaque pixel on retrouve où il était à l'image précédente (vecteurs
// de mouvement), on y lit l'historique, on le borne aux couleurs voisines de l'image
// courante (évite les traînées) et on mélange un peu de l'image courante. Au fil des
// images, chaque pixel devient la moyenne de nombreux échantillons : plus de scintillement.
// (v202) L'alpha de l'historique marque où un objet bougeait (voir `fs_resolve`).

@group(0) @binding(0) var cur_color: texture_2d<f32>;
@group(0) @binding(1) var cur_motion: texture_2d<f32>;
@group(0) @binding(2) var cur_depth: texture_depth_2d;
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var lin_sampler: sampler;
@group(0) @binding(5) var<uniform> params: TaaParams;
@group(0) @binding(6) var prev_depth: texture_depth_2d;

struct TaaParams {
    // xy = taille (px), z = 1 si l'historique est invalide, w = part de l'image courante
    // quand ça bouge
    size: vec4<f32>,
    // x = part de l'image courante pour un pixel immobile (baisse tant que la caméra
    // reste immobile : moyenne de plus en plus longue, image stable) ; y : plus lu (jusqu'à la
    // v373 : 1 quand la scène venait de changer, voir `tiles`) ; (v268) z = pas de la caméra
    // depuis l'image d'avant, rapporté au plan proche, w = angle dont elle a tourné (rad)
    still: vec4<f32>,
    // Échelle de rendu : xy = taille de l'image du monde, z = échelle (1 = pleine taille)
    internal: vec4<f32>,
    // xy = décalage sous-pixel de l'image courante (pixels du monde)
    jitter: vec4<f32>,
    // (v374) Par case de l'écran (16 × 9, ligne par ligne, quatre par vecteur) : images écoulées
    // depuis que la scène y a changé (voir `scene_age`).
    tiles: array<vec4<f32>, 36>,
};

struct FsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> FsOut {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    var o: FsOut;
    o.clip = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(uv.x, 1.0 - uv.y);
    return o;
}

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

/// (v295) « Adapte ce qui ne va pas réalistement, de manière optimisée pour nos FPS » : une
/// lumière forte et colorée (passée par du verre coloré, ou colorée elle-même) blanchissait
/// ce qu'elle éclairait. Chaque canal était coupé à 1 : dès que le plus faible dépassait 1,
/// tout devenait blanc, quelle que soit la couleur. Au-delà de 1, la couleur garde maintenant
/// sa teinte (le canal le plus fort à 1, les autres dans les mêmes proportions), et ne
/// blanchit que peu à peu quand la lumière devient très forte, comme pour l'œil ou une
/// pellicule. Rien ne change jusqu'à 1 ; le passage se fait en douceur entre 1 et 3 (un
/// blanc à peine trop fort reste comme avant). Quelques opérations par pixel.
fn keep_hue(c: vec3<f32>) -> vec3<f32> {
    let m = max(c.r, max(c.g, c.b));
    if m <= 1.0 {
        return c;
    }
    let white = 1.0 - 1.0 / (1.0 + (m - 1.0) * 0.02);
    let kept = mix(c / m, vec3<f32>(1.0), white);
    return mix(min(c, vec3<f32>(1.0)), kept, smoothstep(1.0, 3.0, m));
}

/// (v305) Un échantillon de l'image du monde tel qu'il sera vu : `keep_hue` pour la scène,
/// rien pour le ciel (profondeur 0 : le soleil n'est pas touché, l'écran le coupe à 1 comme
/// avant). En v295, `keep_hue` était fait à la copie à l'écran, après l'anticrénelage, choisi
/// par la profondeur de l'image courante : au bord d'un trou du feuillage devant le ciel, le
/// décalage sous-pixel faisait passer le pixel de « scène » à « ciel » d'une image à l'autre,
/// et une couleur très forte passait du blanc à sa teinte à chaque image (le bloc de feuillage
/// de sa lumière violette « vibrait »). Fait ici, sur chaque échantillon avec sa propre
/// profondeur, le choix est moyenné au fil des images comme le reste : le bord est lissé et
/// immobile. Et une face éclairée des dizaines de fois plus fort que le blanc, à côté d'une
/// face sombre, ne fait plus sauter la moyenne.
fn seen(c: vec3<f32>, depth: f32) -> vec3<f32> {
    return select(c, keep_hue(c), depth > 0.0);
}

/// Lecture bicubique (Catmull-Rom) en 5 lectures bilinéaires au lieu de 9 : les 4 coins,
/// de poids presque nul, sont omis et les poids renormalisés. L'historique reste net.
/// (v204) Rend aussi l'alpha de la lecture du milieu (le marqueur des objets en mouvement,
/// voir `fs_resolve`) : une lecture de moins qu'en le relisant à part.
fn sample_history(uv: vec2<f32>) -> vec4<f32> {
    let size = params.size.xy;
    let pos = uv * size;
    let center = floor(pos - 0.5) + 0.5;
    let f = pos - center;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let off12 = w2 / w12;
    let t0 = (center - 1.0) / size;
    let t3 = (center + 2.0) / size;
    let t12 = (center + off12) / size;
    let wc = w12.x * w12.y;
    let wl = w0.x * w12.y;
    let wr = w3.x * w12.y;
    let wt = w12.x * w0.y;
    let wb = w12.x * w3.y;
    let sc4 = textureSampleLevel(history, lin_sampler, vec2<f32>(t12.x, t12.y), 0.0);
    let sc = sc4.rgb;
    let sl = textureSampleLevel(history, lin_sampler, vec2<f32>(t0.x, t12.y), 0.0).rgb;
    let sr = textureSampleLevel(history, lin_sampler, vec2<f32>(t3.x, t12.y), 0.0).rgb;
    let st = textureSampleLevel(history, lin_sampler, vec2<f32>(t12.x, t0.y), 0.0).rgb;
    let sb = textureSampleLevel(history, lin_sampler, vec2<f32>(t12.x, t3.y), 0.0).rgb;
    let c = (sc * wc + sl * wl + sr * wr + st * wt + sb * wb) / (wc + wl + wr + wt + wb);
    // Sans rebond : les lobes négatifs de Catmull-Rom dépassent de part et d'autre d'un bord
    // net. Repris à chaque image tant que la vue bouge un peu, ce dépassement s'accumulait en
    // liserés sombres autour des blocs, des étoiles et des trous du feuillage. Borné aux
    // lectures elles-mêmes (des moyennes des pixels voisins), il reste net sans liseré.
    let lo = min(min(min(sc, sl), min(sr, st)), sb);
    let hi = max(max(max(sc, sl), max(sr, st)), sb);
    return vec4<f32>(clamp(c, lo, hi), sc4.a);
}

/// (v430) Le voisinage 3 × 3 de `fs_resolve` en cours : sommes des couleurs et de leurs carrés
/// (en YCoCg), leurs bornes, et le voisin le plus proche de la caméra.
struct Hood {
    m1: vec3<f32>,
    m2: vec3<f32>,
    cmin: vec3<f32>,
    cmax: vec3<f32>,
    best_depth: f32,
    best: vec2<i32>,
}

/// (v430) `h` avec le pixel `q` de l'image courante, de profondeur `d` et de couleur vue `rgb`.
fn hood_add(h: Hood, q: vec2<i32>, d: f32, rgb: vec3<f32>) -> Hood {
    var o = h;
    let c = to_ycocg(rgb);
    o.m1 += c;
    o.m2 += c * c;
    o.cmin = min(o.cmin, c);
    o.cmax = max(o.cmax, c);
    if d > o.best_depth {
        o.best_depth = d;
        o.best = q;
    }
    return o;
}

/// (v430) `h` avec le voisin `p + off` de l'image courante (gardé dans l'image), de profondeur `d`.
fn hood_tap(h: Hood, p: vec2<i32>, size: vec2<i32>, off: vec2<i32>, d: f32) -> Hood {
    let q = clamp(p + off, vec2<i32>(0), size - 1);
    return hood_add(h, q, d, seen(textureLoad(cur_color, q, 0).rgb, d));
}

/// (v430) La pente de `fs_resolve` avec un voisin de profondeur `d` : son écart à la profondeur
/// `d_cur` du pixel, rapporté à la plus proche des deux, s'il est sur la même surface (écart de
/// moins de moitié).
fn slope_add(slope: f32, d: f32, d_cur: f32) -> f32 {
    let r = abs(d - d_cur) / max(max(d, d_cur), 1e-7);
    return select(slope, max(slope, r), r < 0.5);
}

/// Rapproche `c` de `center` jusqu'à ce qu'il entre dans la boîte [lo, hi].
fn clip_box(c: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>, center: vec3<f32>) -> vec3<f32> {
    let half = max((hi - lo) * 0.5, vec3<f32>(1e-4));
    let mid = (hi + lo) * 0.5;
    let d = c - mid;
    let t = abs(d / half);
    let m = max(t.x, max(t.y, t.z));
    if m > 1.0 {
        return mid + d / m;
    }
    return c;
}

// (v448) Anticrénelage allégé (voir `fs_resolve`) : `true` dans la variante compilée pour la
// partie graphique intégrée (taa.rs, `Taa::set_light`, qui remplace cette ligne). Une constante
// et non un réglage lu à chaque pixel : sur une carte dédiée, le code compilé reste celui
// d'avant, sans un seul branchement de plus.
const LIGHT: bool = false;

@fragment
fn fs_resolve(i: FsOut) -> @location(0) vec4<f32> {
    // Pixels du monde (plus petit que l'écran si l'échelle de rendu est réduite).
    let size = vec2<i32>(params.internal.xy);
    let upscale = params.internal.z < 0.999;
    // (v448) Anticrénelage allégé (partie graphique intégrée, `Renderer::set_aa_economy`) : le
    // même calcul avec moitié moins de lectures par pixel (27 → 12) : les voisins en croix (5
    // au lieu de 9), le mouvement du pixel et de son voisin le plus proche sans les quatre
    // moyennes autour, l'image d'avant en une lecture (au lieu de cinq), la profondeur d'avant
    // en une lecture groupée (au lieu de deux). « Carte intégrée : échelle de rendu,
    // anticrénelage allégé » (Viendax, 5 décembre) : sur sa HD 630 à 1 920 × 1 080, cette passe
    // prenait 12 ms par image, plus que la scène. Un peu plus de flou quand la vue bouge, des
    // bords un peu moins bien suivis ; rien ne change sur une carte dédiée (`LIGHT`).
    let p = select(vec2<i32>(i.clip.xy), clamp(vec2<i32>(i.uv * params.internal.xy), vec2<i32>(0), size - 1), upscale);
    // Voisinage 3×3 : moyenne et écart type (en YCoCg), et le voisin le plus proche de la
    // caméra (Z inversé : profondeur la plus grande) dont on prend le mouvement — les bords
    // des objets proches suivent ainsi l'objet et non le fond.
    //
    // (v204) Mêmes valeurs, moins de lectures (43 → 26 par pixel) : les neuf profondeurs
    // viennent de quatre lectures groupées (`textureGather` : les quatre pixels autour d'un
    // coin, tels quels), le pixel du milieu n'est plus relu à part, et le mouvement du
    // voisinage se lit en quatre moyennes de 2 × 2 pixels au lieu de neuf pixels.
    let isize = params.internal.xy;
    let corner = vec2<f32>(p);
    // Ordre de `textureGather` : (x0, y1), (x1, y1), (x1, y0), (x0, y0).
    let g00 = textureGather(cur_depth, lin_sampler, corner / isize);
    let g11 = textureGather(cur_depth, lin_sampler, (corner + vec2<f32>(1.0, 1.0)) / isize);
    // (v448) Allégé : ces deux lectures suffisent aux cinq pixels de la croix (haut, gauche et
    // milieu dans la première ; droite et bas dans la seconde). Complet : les deux autres, et
    // les mêmes neuf valeurs qu'avant (le pixel de droite et celui du bas sont les mêmes pixels
    // dans l'une ou l'autre lecture).
    var d2 = g00.y;
    var d5 = g11.z;
    var d6 = g00.y;
    var d7 = g11.x;
    if !LIGHT {
        let g10 = textureGather(cur_depth, lin_sampler, (corner + vec2<f32>(1.0, 0.0)) / isize);
        let g01 = textureGather(cur_depth, lin_sampler, (corner + vec2<f32>(0.0, 1.0)) / isize);
        d2 = g10.z;
        d5 = g10.y;
        d6 = g01.x;
        d7 = g01.y;
    }
    // Les neuf profondeurs, ligne par ligne (dy = -1, 0, 1 ; dx = -1, 0, 1).
    //
    // (v430) Sans tableau ni boucle : les neuf voisins un à un, mêmes calculs dans le même
    // ordre (même image). Avec DXC (le compilateur de shaders de la carte depuis la v422), le
    // tableau des neuf profondeurs, lu à un indice que la boucle faisait varier, restait en
    // mémoire au lieu des registres : l'anticrénelage prenait deux fois plus de temps
    // (0,44 → 0,9-1 ms par image sur la scène de soirée).
    let d0 = g00.w;
    let d1 = g00.z;
    let d3 = g00.x;
    let d4 = g00.y;
    let d8 = g11.y;
    let d_cur = d4;
    // (v268) Le pixel lui-même à profondeur égale (avant : le premier des neuf, celui d'en haut
    // à gauche, dont le mouvement passait à tout un ciel ou un mur plat).
    var h = Hood(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(1e9), vec3<f32>(-1e9), d_cur, p);
    if !LIGHT {
        h = hood_tap(h, p, size, vec2<i32>(-1, -1), d0);
    }
    h = hood_tap(h, p, size, vec2<i32>(0, -1), d1);
    if !LIGHT {
        h = hood_tap(h, p, size, vec2<i32>(1, -1), d2);
    }
    h = hood_tap(h, p, size, vec2<i32>(-1, 0), d3);
    // Le pixel du milieu : sa couleur, et (v371) la part de la lumière sans profondeur (rayons,
    // boules de lumière) dans ce pixel.
    let q4 = clamp(p, vec2<i32>(0), size - 1);
    let texel4 = textureLoad(cur_color, q4, 0);
    let center = seen(texel4.rgb, d4);
    let lit = light_share(texel4);
    h = hood_add(h, q4, d4, center);
    h = hood_tap(h, p, size, vec2<i32>(1, 0), d5);
    if !LIGHT {
        h = hood_tap(h, p, size, vec2<i32>(-1, 1), d6);
    }
    h = hood_tap(h, p, size, vec2<i32>(0, 1), d7);
    if !LIGHT {
        h = hood_tap(h, p, size, vec2<i32>(1, 1), d8);
    }
    let m1 = h.m1;
    let m2 = h.m2;
    let cmin = h.cmin;
    let cmax = h.cmax;
    let best_depth = h.best_depth;
    let best = h.best;
    // Le mouvement de ce pixel du monde (lu ici, avant la couleur : un écran se reconnaît à
    // lui, voir juste en dessous).
    let mv_here = textureLoad(cur_motion, p, 0).xy;
    // Échelle réduite : couleur lue entre les pixels du monde, à l'endroit exact de ce pixel
    // d'écran (décalage sous-pixel annulé) ; sinon le pixel lui-même.
    // (v480) Sauf sur un écran vidéo (`SCREEN_MOTION` de screen.wgsl : y très négatif) : il est
    // dessiné sans le décalage. Relu ici à l'endroit décalé, sa vidéo bougeait du décalage
    // d'une image à l'autre (jusqu'à un pixel du monde : deux pixels de l'écran à 50 %), sans
    // historique pour l'adoucir. « La télé peut avoir des tremblements sur la carte intégrée »
    // (Viendax, 7 décembre) : son échelle de rendu est à 50 % ; aussi toute carte réglée sous
    // 100 %.
    var cur = center;
    if upscale {
        let own_video = mv_here.y < -10000.0;
        let cur_uv = i.uv + select(params.jitter.xy / isize, vec2<f32>(0.0), own_video);
        cur = seen(textureSampleLevel(cur_color, lin_sampler, cur_uv, 0.0).rgb, d_cur);
    }
    // (v202) Un objet bouge tout près (joueur, PNJ qui marche, bras qui balance) : un des
    // neuf pixels bouge de plus d'un centième de pixel. (v204) Lu en quatre moyennes de
    // 2 × 2 pixels, aux quatre coins du pixel : un seul pixel qui bouge de 0,01 y compte
    // pour 0,0025.
    // (v448) Allégé : le mouvement de ce pixel (et plus bas celui de son voisin le plus proche).
    var mmax = dot(mv_here, mv_here) * 0.0625;
    if !LIGHT {
        let ma = textureSampleLevel(cur_motion, lin_sampler, corner / isize, 0.0).xy;
        let mb = textureSampleLevel(cur_motion, lin_sampler, (corner + vec2<f32>(1.0, 0.0)) / isize, 0.0).xy;
        let mc = textureSampleLevel(cur_motion, lin_sampler, (corner + vec2<f32>(0.0, 1.0)) / isize, 0.0).xy;
        let md = textureSampleLevel(cur_motion, lin_sampler, (corner + vec2<f32>(1.0, 1.0)) / isize, 0.0).xy;
        mmax = max(max(dot(ma, ma), dot(mb, mb)), max(dot(mc, mc), dot(md, md)));
    }
    var motion = mv_here;
    // (v268) Le mouvement du voisin le plus proche de la caméra, seulement s'il est à peu près
    // sur la même surface que ce pixel : un pixel nettement derrière lui (le ciel par un trou
    // du feuillage, un mur derrière le bord d'un objet) garde le sien. Avec celui du voisin,
    // il allait chercher l'image d'avant là où était le feuillage, et l'y prenait.
    var d_ref = d_cur;
    if any(best != p) && d_cur >= best_depth * 0.8 {
        motion = textureLoad(cur_motion, best, 0).xy;
        d_ref = best_depth;
        if LIGHT {
            mmax = max(mmax, dot(motion, motion) * 0.0625);
        }
    }
    let near_motion = mmax > 6.25e-6;
    // (v448) Neuf voisins, ou cinq (allégé).
    let taps = select(9.0, 5.0, LIGHT);
    let mean = m1 / taps;
    let sigma = sqrt(max(m2 / taps - mean * mean, vec3<f32>(0.0)));
    let prev_uv = i.uv + motion / params.internal.xy;

    let offscreen = any(prev_uv < vec2<f32>(0.0)) || any(prev_uv > vec2<f32>(1.0));
    if params.size.z > 0.5 || offscreen {
        return vec4<f32>(cur, select(0.0, 1.0, near_motion));
    }

    // (v268) « De la rémanence quand on se déplace autour » (un grand amas de feuillage de la
    // carte Nuke, de nuit : des copies de ses blocs, étalées autour de lui) : là où les voisins
    // mêlent des feuilles sombres et le ciel par leurs trous, les bornes de couleur couvrent
    // les deux, et rien n'empêchait l'image d'avant de garder des feuilles là où il n'y avait
    // plus que du ciel (ou l'inverse), image après image. La caméra bougeant, l'image d'avant
    // n'est reprise que là où elle montrait la même surface : la profondeur de l'image d'avant,
    // là où on la lit (quatre pixels, mêlés selon la distance), comparée à celle de ce pixel,
    // à la marge près de ce que la caméra a parcouru (`still.z` : son pas rapporté au plan
    // proche ; `still.w` : l'angle dont elle a tourné). Une autre surface (un trou découvert,
    // le bord qui a glissé) : l'image courante seule. Caméra immobile : rien ne change (les
    // objets qui bougent ont leur traitement plus bas).
    var conf = 1.0;
    if params.still.z > 0.0 || params.still.w > 0.0 {
        let gp = textureGather(prev_depth, lin_sampler, prev_uv);
        let pf = fract(prev_uv * isize - 0.5);
        // Et la pente de la surface ici (d'un pixel au voisin, sur la même surface : écart de
        // moins de moitié) : un sol vu de loin, presque à plat, change de profondeur de plus
        // de 5 % d'un pixel à l'autre ; sans elle, il aurait perdu son lissage en bougeant.
        // (v430) Les neuf un à un, comme le voisinage plus haut.
        var slope = 0.0;
        slope = slope_add(slope, d1, d_cur);
        slope = slope_add(slope, d3, d_cur);
        slope = slope_add(slope, d4, d_cur);
        slope = slope_add(slope, d5, d_cur);
        slope = slope_add(slope, d7, d_cur);
        if !LIGHT {
            slope = slope_add(slope, d0, d_cur);
            slope = slope_add(slope, d2, d_cur);
            slope = slope_add(slope, d6, d_cur);
            slope = slope_add(slope, d8, d_cur);
        }
        let tol = 0.05 + slope + params.still.z * d_ref + 1.2 * params.still.w;
        // Ordre de `textureGather` : (x0, y1), (x1, y1), (x1, y0), (x0, y0).
        let w4 = vec4<f32>((1.0 - pf.x) * pf.y, pf.x * pf.y, pf.x * (1.0 - pf.y), (1.0 - pf.x) * (1.0 - pf.y));
        let s4 = vec4<f32>(
            same_surface(gp.x, d_ref, tol),
            same_surface(gp.y, d_ref, tol),
            same_surface(gp.z, d_ref, tol),
            same_surface(gp.w, d_ref, tol),
        );
        // Un quart des pixels lus sur la même surface suffit (un bord d'objet, que le décalage
        // sous-pixel fait passer d'un pixel à l'autre, garde son lissage).
        conf = smoothstep(0.0, 0.25, dot(w4, s4));
    }

    // Pixel immobile (caméra arrêtée) : l'historique est exact, seul le décalage sous-pixel
    // change d'une image à l'autre. On l'accepte alors largement (boîte min/max des voisins,
    // mélange lent) pour que la moyenne converge sans scintiller. En mouvement, boîte plus
    // serrée (écart type) et rejet plus rapide, pour éviter les traînées.
    let speed = length(motion);
    // La scène vient de changer ici (chunk chargé, bloc posé, lumière réglée) : comme en
    // mouvement. (v374) « Ici » : dans cette case de l'écran, plus sur tout l'écran.
    let age = scene_age(i.uv);
    let moving = max(smoothstep(0.05, 1.0, speed), select(0.0, 1.0, age < SCENE_FRESH));
    var hist4: vec4<f32>;
    if LIGHT {
        hist4 = textureSampleLevel(history, lin_sampler, prev_uv, 0.0);
    } else {
        hist4 = sample_history(prev_uv);
    }
    let hist_raw = to_ycocg(hist4.rgb);
    // (v202) Alpha de l'historique : 1 là où un objet bougeait à l'image d'avant (et sur
    // un pixel autour), divisé par deux à chaque image. Un PNJ qui marche avance de plus
    // d'un pixel par image : là où il était, plus rien ne bouge, mais l'historique a
    // encore sa couleur.
    let was_moving = hist4.a;
    // (v371) Et là où de la lumière sans profondeur comptait pendant que la caméra se
    // déplaçait (voir `tight`, plus bas) : le pixel qu'un faisceau ou une boule vient de
    // quitter n'a plus leur marque, mais l'image d'avant a encore leur lueur.
    let lit_now = lit * smoothstep(0.0, LIT_STEP, params.still.z);
    let flag = max(max(select(0.0, 1.0, near_motion), was_moving * 0.5), lit_now);
    let recent = near_motion || was_moving > 0.2;
    // Immobile : la géométrie a-t-elle changé ici (bloc posé, chunk chargé) ? On compare la
    // profondeur courante à celles de l'image précédente autour du pixel. Si rien n'a
    // changé, l'historique est bon : on ne le borne que très largement (les détails plus
    // fins qu'un pixel, vus seulement par certains décalages, ne clignotent plus).
    // En croix (le pixel et ses quatre voisins) : suffit à reconnaître la même géométrie.
    // (v204) Deux lectures groupées au lieu de six pixels : les coins haut-gauche et
    // bas-droite du pixel donnent la croix (et deux diagonales, laissées de côté).
    let h0 = textureGather(prev_depth, lin_sampler, corner / isize);
    var h1 = h0.yyyy;
    if !LIGHT {
        h1 = textureGather(prev_depth, lin_sampler, (corner + vec2<f32>(1.0, 1.0)) / isize);
    }
    let d_prev = h0.y;
    let pmin = min(min(d_prev, h0.z), min(min(h0.x, h1.z), h1.x));
    let pmax = max(max(d_prev, h0.z), max(max(h0.x, h1.z), h1.x));
    // (v202) Un objet bouge ou bougeait tout près (`recent`) alors que ce pixel-ci est
    // immobile (caméra arrêtée) : ce qu'il y avait ici à l'image d'avant a pu partir. La
    // croix des profondeurs d'avant (qui recouvre l'objet et le fond à son bord) le
    // prendrait pour la même géométrie et garderait sa couleur : une traînée derrière
    // chaque membre, des contours laissés partout où les PNJ sont passés. Ici, seule la
    // profondeur de ce pixel-ci compte ; si elle a changé, l'historique est celui d'autre
    // chose : l'image courante seule.
    let still_here = dot(mv_here, mv_here) < 1e-4;
    let changed_here = abs(d_prev - d_cur) > d_cur * 0.02 + 1e-7;
    if recent && still_here && changed_here {
        return vec4<f32>(cur, flag);
    }
    let same_geometry = select(
        d_cur >= pmin * 0.98 - 1e-7 && d_cur <= pmax * 1.02 + 1e-7,
        !changed_here,
        recent,
    );
    // Près d'un objet qui bouge : bornes serrées et mélange rapide, comme en mouvement.
    var tight = max(moving, select(0.0, 1.0, recent));
    // (v371) « Améliore le rendu des lumières sur les déplacements rapides » : les rayons d'une
    // lumière et sa boule sont ajoutés à l'image du monde sans profondeur ni mouvement à eux ;
    // leurs pixels ont le mouvement de ce qu'il y a derrière : devant le ciel ou un paysage
    // lointain, aucun quand la caméra se déplace sans tourner. L'image d'avant y était donc
    // reprise au même endroit, bornes larges, un neuvième d'image nouvelle à chaque image : en
    // passant vite, la boule laissait sa lueur derrière elle (et le motif des trous du
    // feuillage qui la cache), les faisceaux bavaient sur une dizaine d'images. Là où cette
    // lumière compte dans le pixel, et seulement quand la caméra se déplace : bornes serrées
    // (ce que montrent les voisins de l'image courante), comme pour ce qui bouge. Les rayons
    // ont déjà leur propre reprise d'une image à l'autre, faite à leur distance
    // (vl_composite.wgsl, `fs_temporal`). Caméra immobile : rien ne change.
    tight = max(tight, lit_now);
    let span = cmax - cmin;
    let margin = select(span * 0.1, span + vec3<f32>(mean.x * 0.5 + 0.02), same_geometry);
    let lo = mix(cmin - margin, max(mean - sigma, cmin), tight);
    let hi = mix(cmax + margin, min(mean + sigma, cmax), tight);
    let hist = clip_box(hist_raw, lo, hi, mean);

    // Historique très corrigé (objet apparu, chunk chargé…) : on reprend l'image courante.
    let rejected = abs(hist_raw.x - hist.x) / max(mean.x, 0.05);
    // (v374) La moyenne d'une case où la scène a changé repart de là (1/9, puis de plus en plus
    // longue), celle des autres continue.
    let still_part = max(params.still.x, 1.0 / min(9.0 + age, 64.0));
    let base = mix(still_part, params.size.w, tight);
    let alpha = clamp(base + speed * 0.01 + rejected * mix(0.5, 2.0, tight), base, 0.8);
    // (v268) Image d'avant d'une autre surface (voir `conf`) : l'image courante.
    let out = mix(hist, to_ycocg(cur), mix(1.0, alpha, conf));
    return vec4<f32>(from_ycocg(out), flag);
}

/// (v374) Images pendant lesquelles une case où la scène a changé est traitée comme en
/// mouvement (bornes serrées, mélange rapide), comme l'était tout l'écran jusqu'à la v373.
const SCENE_FRESH: f32 = 8.0;

/// (v374) Images écoulées depuis que la scène a changé à cet endroit de l'écran (`uv`, 0 … 1) :
/// celles de sa case (`TaaParams::tiles`, 16 × 9 ; `taa::TILES`).
fn scene_age(uv: vec2<f32>) -> f32 {
    let t = clamp(vec2<i32>(uv * vec2<f32>(16.0, 9.0)), vec2<i32>(0), vec2<i32>(15, 8));
    let k = t.y * 16 + t.x;
    let v = params.tiles[k / 4];
    let m = k % 4;
    return select(select(select(v.x, v.y, m == 1), v.z, m == 2), v.w, m == 3);
}

/// (v371) Pas de la caméra d'une image à l'autre (rapporté au plan proche, `still.z`) à partir
/// duquel la lumière sans profondeur n'est plus reprise de l'image d'avant qu'entre des bornes
/// serrées : 0,1, soit un deux-centième de bloc par image (1,5 bloc/s à 300 images/s).
const LIT_STEP: f32 = 0.1;

/// (v371) Part (0 … 1) de la lumière sans profondeur dans un pixel de l'image du monde : les
/// rayons et les boules de lumière y laissent leur marque dans l'alpha (1 + la lumière ajoutée,
/// `taa::LIGHT_LAYER` ; le monde y écrit au plus 1). De 2 % de la lumière du pixel (rien) à
/// 15 % (tout) : en dessous, une traînée ne se verrait pas, et le paysage derrière garde son
/// lissage de pixel immobile.
fn light_share(texel: vec4<f32>) -> f32 {
    let added = max(texel.a - 1.0, 0.0);
    let all = max(max(texel.r, max(texel.g, texel.b)), 1e-4);
    return smoothstep(0.02, 0.15, added / all);
}

/// (v268) La profondeur `dp` de l'image d'avant est-elle celle de la même surface que `d` (Z
/// inversé, 0 : le ciel), à `tol` près (part de la plus proche) ? 1 ou 0.
fn same_surface(dp: f32, d: f32, tol: f32) -> f32 {
    return select(0.0, 1.0, abs(dp - d) <= tol * max(dp, d) + 1e-7);
}

