"""Icône de Minelib (v445) du 5 décembre : « le logo du jeu ne prend pas toute la place comme
les autres icônes et il n'est pas assez visible de loin ; refais une version encore plus simple
du logo simple » (Viendax). Choix de Viendax : la variante A (cube et fusil) à partir de 30 px,
le cube seul en dessous (coin de la fenêtre, 16 à 24 px) ; puis, sur l'icône d'avant : « celle-là
de texture de notre plus gros cube », et « garde les mêmes proportions que le gros cube […] fais
un vrai 3D ».

Le cube du grand logo (`minelib_logo.png`), en vraie 3D : un cube vu en perspective à deux points
de fuite (ses arêtes verticales restent verticales), l'œil à 24° au-dessus de lui et à une
trentaine d'arêtes ; ses sept coins visibles retombent à 3 px près sur ceux du grand cube (sur
600 px). Il remplit la hauteur de l'icône (0,86 fois aussi large que haut). Sa texture, celle du
grand cube : faces sombres (bleu nuit à gauche, violet à droite), un tour, des arêtes et deux
rayures par face en néon, du cyan (à gauche) au magenta (à droite) par le lavande (arête du
milieu), et sur le dessus sombre l'anneau carré autour du cœur blanc (le « cœur de lumière ») :
dessinés sur chaque face, puis mis en perspective avec elle. Le fusil en silhouette noire à
liseré blanc, couché en travers (variante A ; B : le cube seul ; C : dans une tuile arrondie
sombre).

Chaque taille est dessinée à part (coins du cube et rayures recalés sur ses pixels, tour et
arêtes d'au moins un pixel), sur-échantillonnée 8 × puis réduite (moyenne), pour rester nette à
16, 20, 24, 30 et 32 px.

Pour refaire `minelib.ico`, `minelib_logo_simplifie.png` et `minelib.icns` (Pillow) :
    python3 assets/logo/icone.py assets/logo
(v463) Seulement l'icône du Mac (`minelib.icns`, applis du jeu et du lanceur) :
    python3 assets/logo/icone.py assets/logo --icns
(v482) Seulement les icônes de l'iPhone et de l'iPad (`ios/AppIcon*.png`) :
    python3 assets/logo/icone.py ios --ios
"""
import math
import sys
from PIL import Image, ImageChops, ImageDraw

SS = 8  # sur-échantillonnage


def lerp(a, b, t):
    return tuple(int(round(x + (y - x) * t)) for x, y in zip(a, b))


def polygon_mask(size, pts):
    m = Image.new("L", size, 0)
    ImageDraw.Draw(m).polygon(pts, fill=255)
    return m


# Fusil : silhouette en coordonnées locales (longueur 1, y vers le bas), dessinée par
# rectangles (stylisation par gros blocs, lisible à 24 px).
GUN_PARTS_FULL = [
    # (x0, y0, x1, y1)
    (0.00, 0.10, 0.06, 0.26),  # plaque de couche
    (0.04, 0.12, 0.22, 0.22),  # crosse
    (0.20, 0.06, 0.54, 0.21),  # boîte de culasse
    (0.27, 0.00, 0.47, 0.07),  # rail / poignée de transport
    (0.52, 0.08, 0.80, 0.18),  # garde-main
    (0.80, 0.11, 1.00, 0.15),  # canon
    (0.86, 0.03, 0.89, 0.11),  # guidon
    (0.39, 0.21, 0.48, 0.40),  # chargeur
    (0.25, 0.21, 0.32, 0.36),  # poignée
]
GUN_PARTS_SMALL = [
    (0.00, 0.08, 0.26, 0.25),  # crosse (pleine)
    (0.22, 0.04, 0.58, 0.23),  # boîte
    (0.56, 0.08, 1.00, 0.19),  # garde-main + canon
    (0.39, 0.22, 0.52, 0.44),  # chargeur
    (0.24, 0.22, 0.35, 0.40),  # poignée
]


def gun_polys(parts, x0, y0, length, angle_deg, pad=0.0):
    """Les rectangles du fusil tournés de `angle_deg` (négatif : monte vers la droite)
    autour de son origine (x0, y0), agrandis de `pad` (pour le liseré)."""
    a = math.radians(angle_deg)
    ca, sa = math.cos(a), math.sin(a)
    out = []
    for (u0, v0, u1, v1) in parts:
        pts = []
        for (u, v) in [(u0, v0), (u1, v0), (u1, v1), (u0, v1)]:
            # agrandi depuis le centre du rectangle
            cu, cv = (u0 + u1) / 2, (v0 + v1) / 2
            du = (u - cu)
            dv = (v - cv)
            uu = cu + du + math.copysign(pad / length, du)
            vv = cv + dv + math.copysign(pad / length, dv)
            px, py = uu * length, vv * length
            pts.append((x0 + px * ca - py * sa, y0 + px * sa + py * ca))
        out.append(pts)
    return out


# (v445) L'œil, comme pour le grand cube du logo. Cube [-1, 1]³, y vers le haut ; l'œil sur
# sa diagonale (x = z), le regard à l'horizontale : perspective à deux points de fuite.
EYE_DIST = 57.5   # de l'œil à l'axe vertical du cube, à l'horizontale (en demi-arêtes)
EYE_ABOVE = 25.5  # de l'œil au-dessus du cube, à la verticale (en demi-arêtes)
CORNERS = {
    "T": (-1, 1, -1),   # dessus, coin du fond
    "L": (-1, 1, 1),    # dessus, à gauche
    "R": (1, 1, -1),    # dessus, à droite
    "C": (1, 1, 1),     # dessus, coin de devant (haut de l'arête du milieu)
    "B": (1, -1, 1),    # bas de l'arête du milieu
    "LL": (-1, -1, 1),  # bas, à gauche
    "LR": (1, -1, -1),  # bas, à droite
}

# Couleurs et proportions du grand cube, relevées sur le logo simplifié d'avant (v409).
NEON_LEFT = (70, 223, 254)    # tour et rayures de la face gauche, côté extérieur
NEON_MID = (180, 144, 252)    # arête du milieu
NEON_RIGHT = (234, 70, 255)   # tour et rayures de la face droite, côté extérieur
FACE_LEFT = (18, 62, 118)
FACE_RIGHT = (86, 24, 118)
FACE_TOP = (30, 22, 70)
CORE = (255, 240, 255)
# Dessus : côté (fraction du côté du dessus) des carrés de l'anneau (dehors, dedans) et du cœur.
RING_OUT, RING_IN, CORE_SIZE = 0.535, 0.39, 0.224
# Rayures des faces : de .. à .. (fractions de la largeur de la face depuis son bord extérieur),
# et haut et bas (fractions de la hauteur de la face).
STRIPES = [(0.235, 0.33), (0.43, 0.53)]
STRIPE_TOP, STRIPE_BOTTOM = 0.197, 0.79
# Tour du cube et arêtes (fractions de la largeur du cube).
EDGE_OUT, EDGE_IN = 0.02, 0.025


def project(p):
    """Le point `p` = (x, y, z) du cube vu de l'œil : (x, y) à l'écran, y vers le bas, en
    demi-largeurs du cube (les coins L et R à x = -1 et 1)."""
    x, y, z = p
    depth = EYE_DIST - (x + z) / math.sqrt(2)
    side = (x - z) / math.sqrt(2)
    down = 1 + EYE_ABOVE - y
    f = EYE_DIST / math.sqrt(2)
    return (f * side / depth, f * down / depth)


def homography(src, dst):
    """La transformation projective qui envoie les quatre points `src` sur les quatre `dst`
    (celle d'une face plane vue en perspective)."""
    a, b = [], []
    for (x, y), (X, Y) in zip(src, dst):
        a.append([x, y, 1, 0, 0, 0, -X * x, -X * y])
        b.append(X)
        a.append([0, 0, 0, x, y, 1, -Y * x, -Y * y])
        b.append(Y)
    # Élimination de Gauss (8 × 8), pivot partiel.
    k = len(b)
    for i in range(k):
        p = max(range(i, k), key=lambda r: abs(a[r][i]))
        a[i], a[p] = a[p], a[i]
        b[i], b[p] = b[p], b[i]
        for r in range(i + 1, k):
            f = a[r][i] / a[i][i]
            for c in range(i, k):
                a[r][c] -= f * a[i][c]
            b[r] -= f * b[i]
    h = [0.0] * k
    for i in reversed(range(k)):
        h[i] = (b[i] - sum(a[i][c] * h[c] for c in range(i + 1, k))) / a[i][i]
    return h + [1.0]


def apply(h, p):
    x, y = p
    w = h[6] * x + h[7] * y + h[8]
    return ((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w)


def neon(t):
    """La couleur néon à `t` (0 : bord gauche du cube, 0,5 : arête du milieu, 1 : bord droit)."""
    t = min(1.0, max(0.0, t))
    return lerp(NEON_LEFT, NEON_MID, t * 2) if t < 0.5 else lerp(NEON_MID, NEON_RIGHT, t * 2 - 1)


def neon_gradient(S, x_left, x_right):
    row = Image.new("RGBA", (S, 1))
    for x in range(S):
        row.putpixel((x, 0), neon((x + 0.5 - x_left) / max(1, x_right - x_left)) + (255,))
    return row.resize((S, S), Image.NEAREST)


def inset_convex(pts, dist):
    """Le polygone convexe `pts` rentré de `dist` (chaque côté avancé vers l'intérieur)."""
    k = len(pts)
    gx = sum(p[0] for p in pts) / k
    gy = sum(p[1] for p in pts) / k
    lines = []
    for i in range(k):
        (x0, y0), (x1, y1) = pts[i], pts[(i + 1) % k]
        dx, dy = x1 - x0, y1 - y0
        ln = math.hypot(dx, dy)
        nx, ny = -dy / ln, dx / ln
        if (gx - (x0 + x1) / 2) * nx + (gy - (y0 + y1) / 2) * ny < 0:
            nx, ny = -nx, -ny
        lines.append(((x0 + nx * dist, y0 + ny * dist), (dx, dy)))
    out = []
    for i in range(k):
        (p, r), (q, s) = lines[i - 1], lines[i]
        den = r[0] * s[1] - r[1] * s[0]
        t = ((q[0] - p[0]) * s[1] - (q[1] - p[1]) * s[0]) / den
        out.append((p[0] + t * r[0], p[1] + t * r[1]))
    return out


def thick_segment(a, b, w):
    """Le segment `a`–`b` en épaisseur `w`, prolongé de `w / 2` aux deux bouts (les arêtes se
    rejoignent sans trou ; ce qui dépasse du cube est coupé ensuite)."""
    dx, dy = b[0] - a[0], b[1] - a[1]
    ln = math.hypot(dx, dy)
    ux, uy = dx / ln, dy / ln
    nx, ny = -uy * w / 2, ux * w / 2
    a = (a[0] - ux * w / 2, a[1] - uy * w / 2)
    b = (b[0] + ux * w / 2, b[1] + uy * w / 2)
    return [(a[0] + nx, a[1] + ny), (b[0] + nx, b[1] + ny), (b[0] - nx, b[1] - ny), (a[0] - nx, a[1] - ny)]


def stripe_spans(h_left, first_px):
    """Les rayures de la face gauche, en fractions de sa largeur (u), recalées pour que leurs
    bords tombent sur des pixels de la taille finale : d'au moins un pixel, un pixel au moins
    entre elles et après le tour (à partir de la colonne `first_px`)."""
    def x_at(u):
        return apply(h_left, (u, 0.0))[0] / SS

    def u_at(x):
        lo, hi = 0.0, 1.0
        for _ in range(60):
            mid = (lo + hi) / 2
            if x_at(mid) < x:
                lo = mid
            else:
                hi = mid
        return (lo + hi) / 2

    out = []
    free = first_px
    for d0, d1 in STRIPES:
        x0, x1 = x_at(d0), x_at(d1)
        w = max(1, round(x1 - x0))
        a = max(free, round((x0 + x1) / 2 - w / 2))
        out.append((u_at(a), u_at(a + w)))
        free = a + w + 1
    return out


def draw_icon(n, variant):
    """Icône de `n` × `n` px, variante 'A', 'B' ou 'C'."""
    S = n * SS
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    tile = variant == "C"
    if tile:
        r = int(S * 0.22)
        d.rounded_rectangle([0, 0, S - 1, S - 1], radius=r, fill=(24, 18, 44, 255))
        inset = 0.12
    else:
        inset = 0.0
    lo, hi = inset, 1.0 - inset
    span = hi - lo

    # Le cube en perspective, qui remplit la hauteur ; ses coins sur les pixels de la taille
    # finale (multiples de SS), symétriques autour du milieu.
    pts = {k: project(v) for k, v in CORNERS.items()}
    y_top = pts["T"][1]
    scale = S * span / (pts["B"][1] - y_top)

    def snap(v):
        return round(v / SS) * SS

    def row(name):
        return snap(S * lo + (pts[name][1] - y_top) * scale)

    mid = S / 2
    half = snap(scale)
    T = (mid, row("T"))
    L = (mid - half, row("L"))
    R = (mid + half, L[1])
    C = (mid, row("C"))
    B = (mid, row("B"))
    LL = (mid - half, row("LL"))
    LR = (mid + half, LL[1])

    # (v445) La texture du grand cube (« celle-là de texture de notre plus gros cube »,
    # Viendax, sur l'icône d'avant), dessinée sur chaque face (u, v de 0 à 1) puis mise en
    # perspective avec elle : faces sombres, tour, arêtes et rayures néon du cyan (gauche) au
    # magenta (droite) par le lavande (arête du milieu), et sur le dessus l'anneau carré autour
    # du cœur blanc.
    unit = [(0, 0), (1, 0), (1, 1), (0, 1)]
    h_left = homography(unit, [L, C, B, LL])   # u : du bord extérieur à l'arête du milieu
    h_top = homography(unit, [T, R, C, L])     # (0, 0) : le coin du fond
    hexa = [T, R, LR, B, LL, L]
    d.polygon([L, C, B, LL], fill=FACE_LEFT + (255,))
    d.polygon([C, R, LR, B], fill=FACE_RIGHT + (255,))
    d.polygon([T, R, C, L], fill=FACE_TOP + (255,))

    neon_mask = Image.new("L", (S, S), 0)
    m = ImageDraw.Draw(neon_mask)
    width = R[0] - L[0]
    # Le tour, en dedans du cube (un pixel au moins).
    e_out = max(SS, width * EDGE_OUT)
    m.polygon(hexa, fill=255)
    m.polygon(inset_convex(hexa, e_out), fill=0)
    # Les arêtes de devant du dessus, et celle du milieu (deux pixels pleins en petit : une
    # arête d'un pixel posée entre deux colonnes en ferait deux à moitié).
    e_in = max(SS, width * EDGE_IN)
    for a, b in [(L, C), (C, R)]:
        m.polygon(thick_segment(a, b, e_in), fill=255)
    e_mid = max(2 * SS, width * EDGE_IN) if n <= 48 else e_in
    m.polygon(thick_segment(C, B, e_mid), fill=255)
    # Deux rayures par face, en miroir sur la face droite (le cube est symétrique).
    first = (L[0] + max(SS, round(e_out / SS) * SS)) / SS + 1
    for ua, ub in stripe_spans(h_left, first):
        quad = [apply(h_left, (ua, STRIPE_TOP)), apply(h_left, (ub, STRIPE_TOP)),
                apply(h_left, (ub, STRIPE_BOTTOM)), apply(h_left, (ua, STRIPE_BOTTOM))]
        m.polygon(quad, fill=255)
        m.polygon([(S - x, y) for x, y in quad], fill=255)

    # L'anneau du dessus : deux carrés du dessus, autour de son milieu.
    def top_square(side):
        a, b = 0.5 - side / 2, 0.5 + side / 2
        return [apply(h_top, p) for p in [(a, a), (b, a), (b, b), (a, b)]]

    m.polygon(top_square(RING_OUT), fill=255)
    m.polygon(top_square(RING_IN), fill=0)
    # Rien hors du cube.
    neon_mask = ImageChops.multiply(neon_mask, polygon_mask((S, S), hexa))
    img.paste(neon_gradient(S, L[0], R[0]), (0, 0), neon_mask)
    # Le cœur blanc.
    d.polygon(top_square(CORE_SIZE), fill=CORE + (255,))

    if variant in ("A", "C"):
        parts = GUN_PARTS_SMALL if n <= 24 else GUN_PARTS_FULL
        length = S * span * 0.94
        x0 = S * (lo + span * 0.03)
        y0 = S * (lo + span * 0.66)
        ang = -14.0
        pad = max(SS * 1.0, S * 0.03)
        for poly in gun_polys(parts, x0, y0, length, ang, pad=pad):
            d.polygon(poly, fill=(250, 250, 255, 255))
        for poly in gun_polys(parts, x0, y0, length, ang):
            d.polygon(poly, fill=(14, 11, 24, 255))
        # Liseré magenta le long du corps (les lumières du fusil).
        if n >= 32:
            for poly in gun_polys([(0.24, 0.115, 0.78, 0.135)], x0, y0, length, ang):
                d.polygon(poly, fill=(240, 80, 255, 255))

    return img.resize((n, n), Image.BOX)


ICO_SIZES = [16, 20, 24, 30, 32, 36, 40, 48, 64, 96, 128, 256]


def icon_frame(n):
    """L'image de `n` px du `.ico` : le cube seul jusqu'à 24 px, cube et fusil au-delà. En
    petit aussi, la texture du grand cube, dessinée à sa taille : réduite depuis la grande,
    ses arêtes et ses rayures s'effaçaient (moins d'un pixel)."""
    return draw_icon(n, "B") if n <= 24 else draw_icon(n, "A")


def write_ico(path):
    """`minelib.ico` : le cube seul jusqu'à 24 px, cube et fusil au-delà ; images PNG."""
    import io
    import struct

    frames = []
    for n in ICO_SIZES:
        buf = io.BytesIO()
        icon_frame(n).save(buf, format="PNG", optimize=True)
        frames.append((n, buf.getvalue()))
    out = bytearray(struct.pack("<HHH", 0, 1, len(frames)))
    off = 6 + 16 * len(frames)
    data = bytearray()
    for n, png in frames:
        out += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(png), off + len(data))
        data += png
    with open(path, "wb") as f:
        f.write(out + data)


# (v463) Icône du Mac (`.icns`) : ses types et la taille de leur image PNG. Les types « @2x »
# (ic11 à ic14, ic10) sont ceux des écrans Retina.
ICNS_TYPES = [
    (b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256),
    (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256),
    (b"ic14", 512),
]


def write_icns(path):
    """`minelib.icns` : la même icône pour le Mac (appli du jeu et du lanceur), de 16 à
    1024 px ; le cube seul jusqu'à 24 px, cube et fusil au-delà, comme le `.ico`."""
    import io
    import struct

    pngs = {}
    for _, n in ICNS_TYPES:
        if n not in pngs:
            buf = io.BytesIO()
            icon_frame(n).save(buf, format="PNG", optimize=True)
            pngs[n] = buf.getvalue()
    body = bytearray()
    for kind, n in ICNS_TYPES:
        body += kind + struct.pack(">I", 8 + len(pngs[n])) + pngs[n]
    with open(path, "wb") as f:
        f.write(b"icns" + struct.pack(">I", 8 + len(body)) + body)


# (v477) Icônes Android (`mipmap-<densité>/ic_launcher.png`) : la taille de l'icône pour chaque
# densité d'écran (48 px à la densité de base).
ANDROID_DENSITIES = [("mdpi", 48), ("hdpi", 72), ("xhdpi", 96), ("xxhdpi", 144), ("xxxhdpi", 192)]


def write_android(res):
    """Icônes de l'appli Android (le jeu et son lanceur) : la même icône que le `.ico`, cube
    et fusil, de 48 à 192 px."""
    import os

    for density, n in ANDROID_DENSITIES:
        folder = os.path.join(res, f"mipmap-{density}")
        os.makedirs(folder, exist_ok=True)
        icon_frame(n).save(os.path.join(folder, "ic_launcher.png"), optimize=True)


# (v482) Icônes de l'iPhone et de l'iPad (`ios/`, nommées comme dans `ios/Info.plist`) : leur
# taille en pixels. iOS arrondit lui-même les coins, mais montre en noir ce qui est transparent :
# l'icône est posée sur un fond sombre (le bleu nuit des faces du cube), un peu en retrait des
# bords.
IOS_ICONS = [
    ("AppIcon60x60@2x.png", 120), ("AppIcon60x60@3x.png", 180),
    ("AppIcon76x76@2x.png", 152), ("AppIcon83.5x83.5@2x.png", 167),
]
IOS_BACKGROUND = (18, 14, 40)


def write_ios(folder):
    """Icônes de l'appli pour iPhone et iPad : cube et fusil sur fond sombre, de 120 à 180 px."""
    import os

    os.makedirs(folder, exist_ok=True)
    for name, n in IOS_ICONS:
        inner = round(n * 0.84)
        tile = Image.new("RGB", (n, n), IOS_BACKGROUND)
        icon = icon_frame(inner)
        off = (n - inner) // 2
        tile.paste(icon, (off, off), icon)
        tile.save(os.path.join(folder, name), optimize=True)


if __name__ == "__main__":
    out = sys.argv[1]
    # (v477) `--android` : seulement les icônes de l'appli Android (`out` : son dossier `res`).
    if "--android" in sys.argv[2:]:
        write_android(out)
        sys.exit(0)
    # (v482) `--ios` : seulement les icônes de l'iPhone et de l'iPad (`out` : le dossier `ios`).
    if "--ios" in sys.argv[2:]:
        write_ios(out)
        sys.exit(0)
    # (v463) `--icns` : seulement l'icône du Mac (les deux autres fichiers restent tels quels).
    if "--icns" not in sys.argv[2:]:
        write_ico(f"{out}/minelib.ico")
        draw_icon(1024, "A").save(f"{out}/minelib_logo_simplifie.png", optimize=True)
    write_icns(f"{out}/minelib.icns")
