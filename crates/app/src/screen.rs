//! Écrans vidéo : l'objet « Écran vidéo » qu'on pose sur un mur ou un sol (« utiliser »,
//! clic droit), qu'on touche en le visant (« utiliser » : écran tactile) et qu'on casse
//! comme un bloc (« casser », clic gauche ; l'objet revient, hors créatif). (v441) Accroupi
//! aussi, « utiliser » le touche ; aucun bloc ne se pose à travers lui, et (v445) aucun
//! dans les cases qu'il traverse (`Placed::occupies`).
//!
//! Chaque écran posé a une hitbox : une boîte fine collée à son mur, qu'on vise (contour
//! comme un bloc), qui arrête le joueur et qu'on casse. Les écrans sont enregistrés avec
//! le monde (`screens.txt`).
//!
//! [`Displays`] est ce qu'affichent les écrans : chacun a sa propre page, un onglet du
//! navigateur Chromium (programme `minelib-browser`, lancé à part), ou sa mire si le
//! navigateur n'est pas installé. Il reçoit le survol, l'appui, le relâchement et la
//! molette en coordonnées de l'écran (0..1, origine en haut à gauche) et les transmet à la
//! page. Un clic dans un champ de texte y envoie le clavier (`editing`) tant que le
//! réticule reste sur l'écran ; un clic ailleurs dans la page ou Échap le rend au jeu.

use std::path::Path;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use minelib_render::{ScreenAnchor, Ui, VmVertex};

/// Taille d'un écran normal : 16:9, 4 blocs de large.
const WIDTH: f32 = 4.0;
const HEIGHT: f32 = 2.25;
/// Tailles d'écran (un objet chacune), en fois la taille normale : petit (2 × 1,125
/// blocs), normal (4 × 2,25), grand (8 × 4,5), géant (32 × 18).
pub const SIZES: [f32; 4] = [0.5, 1.0, 2.0, 8.0];
/// Indice de la taille normale dans `SIZES`.
pub const NORMAL: u8 = 1;

/// Nom de l'objet écran de taille `size` (indice dans `SIZES`).
pub fn size_name(size: u8) -> &'static str {
    match size {
        0 => "Petit écran vidéo",
        2 => "Grand écran vidéo",
        3 => "Écran vidéo géant",
        _ => "Écran vidéo",
    }
}

/// Largeur et hauteur (blocs) d'un écran de taille `size`.
pub fn dims(size: u8) -> (f32, f32) {
    let k = SIZES[usize::from(size.min(3))];
    (WIDTH * k, HEIGHT * k)
}
/// Décollé de sa face (pas de scintillement avec le bloc) et épaisseur de sa hitbox.
const GAP: f32 = 0.02;
const THICK: f32 = 0.06;
/// Au plus tant d'écrans par monde.
pub const MAX_SCREENS: usize = 64;
/// Fichier des écrans, dans le dossier du monde.
const FILE: &str = "screens.txt";

/// Un écran posé : le bloc qui le porte, la face où il est posé (normale), la direction
/// vers laquelle il regarde (horizontale, sur un axe) et sa taille (indice dans `SIZES`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub block: [i32; 3],
    pub normal: [i32; 3],
    pub facing: [i32; 3],
    pub size: u8,
}

impl Placed {
    /// Écran de taille `size` posé sur la face `normal` du bloc `block`. Sur un mur il
    /// regarde hors du mur ; sur un sol ou un plafond il se dresse, tourné vers le joueur
    /// (`eye`), sur l'axe le plus proche (comme les panneaux).
    pub fn new(block: [i32; 3], normal: [i32; 3], eye: Vec3, size: u8) -> Self {
        let facing = if normal[1] == 0 {
            normal
        } else {
            let face = center_of(block) + ivec(normal) * 0.5;
            let d = eye - face;
            if d.x.abs() >= d.z.abs() {
                [d.x.signum() as i32, 0, 0]
            } else {
                [0, 0, d.z.signum() as i32]
            }
        };
        Self {
            block,
            normal,
            facing,
            size: size.min(3),
        }
    }

    /// Où dessiner l'écran. Le bas de l'écran est au point posé : sur un mur, au bas du
    /// bloc visé (centré sur lui en largeur) ; sur un sol, sur le sol. Sous un plafond,
    /// il pend (son haut au plafond).
    pub fn anchor(&self) -> ScreenAnchor {
        let (width, height) = dims(self.size);
        let n = ivec(self.normal);
        let f = ivec(self.facing);
        let face = center_of(self.block) + n * 0.5;
        let center = if self.normal[1] == 0 {
            face + n * GAP + Vec3::Y * (height * 0.5 - 0.5)
        } else {
            face + Vec3::Y * n.y * (height * 0.5 + GAP)
        };
        let up = Vec3::Y;
        let right = (-f).cross(up);
        ScreenAnchor {
            center: center.into(),
            right: right.into(),
            up: up.into(),
            size: [width, height],
            // Les boutons, le curseur et l'onde : mis par la session.
            reveal: [0.0; 2],
            cursor: [0.0; 4],
            ripple: [0.0, 0.0, -1.0, 0.0],
        }
    }

    /// (v461) L'écran comme une ligne de `screens.txt` : bloc, face, direction, taille (ce que
    /// garde le monde en ligne : `BuildMsg::ScreenPut`, `Screen`).
    pub fn to_line(self) -> [i32; 10] {
        let [b, n, f] = [self.block, self.normal, self.facing];
        [b[0], b[1], b[2], n[0], n[1], n[2], f[0], f[1], f[2], i32::from(self.size)]
    }

    /// (v461) L'écran d'une ligne (`to_line`).
    pub fn from_line(l: [i32; 10]) -> Self {
        Self {
            block: [l[0], l[1], l[2]],
            normal: [l[3], l[4], l[5]],
            facing: [l[6], l[7], l[8]],
            size: l[9].clamp(0, 3) as u8,
        }
    }

    /// Numéro de l'écran, tiré de sa place (bloc et face) : le même pour tous les joueurs
    /// et d'une partie à l'autre (FNV-1a).
    pub fn id(&self) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        for v in self.block.iter().chain(&self.normal) {
            for b in v.to_le_bytes() {
                h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
            }
        }
        h
    }

    /// (v488) Le rectangle de l'écran pour les lumières : il arrête celles qui ont des ombres
    /// (`minelib_render::LightPanel`), ses deux faces pareil.
    pub fn light_panel(&self) -> minelib_render::LightPanel {
        let a = self.anchor();
        minelib_render::LightPanel {
            center: a.center,
            half_right: (Vec3::from(a.right) * a.size[0] * 0.5).to_array(),
            half_up: (Vec3::from(a.up) * a.size[1] * 0.5).to_array(),
        }
    }

    /// Hitbox : coins min et max (monde). Collée à sa face, `THICK` d'épaisseur.
    pub fn hitbox(&self) -> (Vec3, Vec3) {
        let a = self.anchor();
        let (width, height) = (a.size[0], a.size[1]);
        let c = Vec3::from(a.center);
        let f = ivec(self.facing);
        let half =
            (Vec3::from(a.right) * width * 0.5).abs() + (Vec3::from(a.up) * height * 0.5).abs();
        // Sur un mur, de la face du bloc jusqu'à un peu devant l'écran ; debout, centrée.
        let (back, front) = if self.normal[1] == 0 {
            (GAP, THICK - GAP)
        } else {
            (THICK * 0.5, THICK * 0.5)
        };
        let p0 = c - f * back - half;
        let p1 = c + f * front + half;
        (p0.min(p1), p0.max(p1))
    }

    /// (v445) L'écran prend-il de la place dans la case (bloc) `p` ? Oui si sa hitbox y entre
    /// (rognée d'un millième : un écran qui ne fait que toucher une face de la case ne la
    /// prend pas). « Je ne dois pas pouvoir poser de bloc dans les blocs de place que prend la
    /// télé » (Viendax, 5 décembre) : aucune de ces cases ne reçoit de bloc.
    pub fn occupies(&self, p: [i32; 3]) -> bool {
        const E: f32 = 1e-3;
        let (min, max) = self.hitbox();
        (0..3).all(|k| (p[k] as f32) < max[k] - E && (p[k] as f32 + 1.0) > min[k] + E)
    }
}

fn ivec(v: [i32; 3]) -> Vec3 {
    Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)
}

fn center_of(b: [i32; 3]) -> Vec3 {
    Vec3::new(b[0] as f32 + 0.5, b[1] as f32 + 0.5, b[2] as f32 + 0.5)
}

/// Écrans enregistrés dans le dossier du monde (aucun si le fichier manque). Une ligne
/// par écran : bloc, face, direction, taille (absente avant la v160 : normale). (v309) Le
/// bloc est enregistré à sa place absolue ; rendu compté depuis l'origine de la partie
/// `origin` (`World::origin_blocks`).
pub fn load(dir: &Path, origin: [i32; 3]) -> Vec<Placed> {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| {
            let n: Vec<i32> = l
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            (n.len() == 9 || n.len() == 10).then(|| Placed {
                // (v309) La place la plus proche de l'origine, sur la carte bouclée.
                block: [
                    minelib_world::lap::wrap_block(n[0] as i64 - origin[0] as i64),
                    n[1],
                    minelib_world::lap::wrap_block(n[2] as i64 - origin[2] as i64),
                ],
                normal: [n[3], n[4], n[5]],
                facing: [n[6], n[7], n[8]],
                size: n.get(9).map_or(NORMAL, |&k| k.clamp(0, 3) as u8),
            })
        })
        .take(MAX_SCREENS)
        .collect()
}

/// (v442) Les écrans d'un joueur le suivent d'un dossier à l'autre du même monde : ceux de
/// `src` (sa copie en ligne) sont recopiés dans `dst` (la carte où il rejoue ce monde, réveillé
/// par le relais) si `dst` n'en a jamais eu (pas de fichier : un fichier, même sans écran, dit
/// qu'il les y a déjà posés ou cassés). Rend combien d'écrans ont été repris.
pub fn carry_over(src: &Path, dst: &Path) -> Option<usize> {
    if src == dst || dst.join(FILE).exists() {
        return None;
    }
    let text = std::fs::read_to_string(src.join(FILE)).ok()?;
    let n = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).count();
    if n == 0 {
        return None;
    }
    std::fs::create_dir_all(dst).ok()?;
    std::fs::write(dst.join(FILE), text).ok()?;
    Some(n)
}

/// Enregistre les écrans dans le dossier du monde. (v309) `origin` : celle de la partie, les
/// blocs sont écrits à leur place absolue.
pub fn save(dir: &Path, screens: &[Placed], origin: [i32; 3]) {
    let mut text =
        String::from("# Écrans vidéo : bloc (x y z), face (normale), direction, taille\n");
    for s in screens {
        // (v309) Sur la carte bouclée.
        let b = [
            minelib_world::lap::wrap_block(s.block[0] as i64 + origin[0] as i64),
            s.block[1],
            minelib_world::lap::wrap_block(s.block[2] as i64 + origin[2] as i64),
        ];
        let [n, f] = [s.normal, s.facing];
        text += &format!(
            "{} {} {} {} {} {} {} {} {} {}\n",
            b[0], b[1], b[2], n[0], n[1], n[2], f[0], f[1], f[2], s.size
        );
    }
    if let Err(e) = std::fs::write(dir.join(FILE), text) {
        log::warn!("écrans non enregistrés : {e}");
    }
}

/// Point de l'écran `a` visé par le rayon `eye + t·dir` (0 < t ≤ `limit`) : distance `t`
/// et coordonnées de l'écran (0..1, origine en haut à gauche). `None` si le rayon passe
/// à côté, ou arrive par le dos ou la tranche.
/// (v213) Volume des écrans en pour cent, pour le navigateur.
fn volume_pct(v: f32) -> u32 {
    (v.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// (v210) L'adresse d'un état de page (`{"u":…}`).
fn page_address(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.get("u")?.as_str().map(|u| u.chars().take(2048).collect())
}

/// (v243) Une vidéo joue-t-elle dans la page (temps connu, pas en pause) ?
/// (v253) La page du lecteur montre-t-elle sa file d'attente (`o`) et (v257) la recherche à
/// côté (`r`), (v265) sur quel site (`"yt"`, `"dm"`, `"vm"`, ou rien) ? `None` : pas dit.
fn page_panel(json: &str) -> Option<(bool, &'static str)> {
    let v = serde_json::from_str::<serde_json::Value>(json).ok()?;
    let o = v.get("o")?.as_bool()?;
    let r = match v.get("r") {
        Some(serde_json::Value::Bool(true)) => "yt",
        Some(serde_json::Value::String(s)) => site_recherche(s).unwrap_or(""),
        _ => "",
    };
    Some((o, r))
}

/// (v265) Les sites où chercher une vidéo depuis la file (un bouton chacun) : leur code et
/// la page où commencer.
pub const SITES_RECHERCHE: [(&str, &str); 3] = [
    ("yt", RECHERCHE_VIDEO),
    ("dm", "https://www.dailymotion.com/"),
    // (v284) Vimeo a fermé la recherche de son site en Europe : une page à nous, qui
    // cherche par Google (voir `edge::scripts::RECHERCHE_VIMEO`).
    ("vm", crate::edge::scripts::RECHERCHE_VIMEO),
];

/// (v265) Le code d'un site où chercher (`yt`, `dm`, `vm`, ou leur nom en entier).
fn site_recherche(s: &str) -> Option<&'static str> {
    Some(match s {
        "yt" | "youtube" => "yt",
        "dm" | "dailymotion" => "dm",
        "vm" | "vimeo" => "vm",
        _ => return None,
    })
}

/// (v257) Un ordre de la page du lecteur pour la recherche à côté
/// (`{"recherche":true|false}`, (v265) ou le site : `"yt"`, `"dm"`, `"vm"`) ; `None` : un
/// autre ordre (pour regarder ensemble). `Some(None)` : la fermer.
fn ordre_recherche(json: &str) -> Option<Option<&'static str>> {
    let v = serde_json::from_str::<serde_json::Value>(json).ok()?;
    match v.get("recherche")? {
        serde_json::Value::Bool(true) => Some(Some("yt")),
        serde_json::Value::Bool(false) => Some(None),
        serde_json::Value::String(s) => Some(site_recherche(s)),
        _ => None,
    }
}

/// (v289) Un bouton du haut du volet : Google, (v291) Twitch, la page précédente, la
/// suivante.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Nav {
    Google,
    Twitch,
    Retour,
    Suivant,
}

/// (v492) Un bouton du volet qui parle au jeu, pas à la page (la télé en plein écran) :
/// ouvrir le tchat, sortir du plein écran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Jeu {
    Tchat,
    Sortir,
}

/// (v492) L'ordre d'un de ces boutons (`{"jeu":"tchat"|"sortir"}`).
fn ordre_jeu(json: &str) -> Option<Jeu> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    match v.get("jeu")?.as_str()? {
        "tchat" => Some(Jeu::Tchat),
        "sortir" => Some(Jeu::Sortir),
        _ => None,
    }
}

/// (v289) L'ordre d'un bouton du haut du volet
/// (`{"nav":"google"|"twitch"|"retour"|"suivant"}`).
fn ordre_nav(json: &str) -> Option<Nav> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    match v.get("nav")?.as_str()? {
        "google" => Some(Nav::Google),
        "twitch" => Some(Nav::Twitch),
        "retour" => Some(Nav::Retour),
        "suivant" => Some(Nav::Suivant),
        _ => None,
    }
}

/// (v289) Ce que le volet d'un écran doit montrer (`__mlb.etat` de `panneau.html`) : la
/// playlist (`f`, v291 : entière, vues comprises ; un numéro invalide devient vide, les rangs
/// restent), le rang de celle en cours (`c`, -1 sans rien ; (v441) la longueur de `f` quand
/// plus rien n'est en cours après les vues), si elle est en pause (`p`) et si
/// la page de l'écran la montre (`i`) — sinon un clic sur elle la reprend —, les pages où
/// aller (`h` : 1 retour, 2 suivant), la recherche ouverte (`r` : son site, ou rien), si
/// l'on est en ligne (`l`), et (v492) si l'écran est en plein écran (`t` : le volet montre
/// alors le bouton du tchat et celui qui en sort).
fn etat_volet(t: &Tab) -> String {
    let file: Vec<&str> = t
        .file
        .iter()
        .map(|v| if crate::watch::valid_id(v) { v.as_str() } else { "" })
        .collect();
    let c = t.pos.map_or(-1, |p| p as i64);
    let cur = t.pos.and_then(|p| t.file.get(p));
    let ici = cur.is_some() && crate::watch::video_of(&t.addr).as_ref() == cur;
    let r = t.cote.as_ref().filter(|c| c.voulue).map_or("", |c| c.site);
    serde_json::json!({
        "f": file, "c": c, "p": t.pause, "e": t.fini, "i": ici, "h": t.history, "r": r, "l": t.en_ligne,
        "t": t.grand
    })
    .to_string()
}

/// (v377) Une publicité joue-t-elle dans la page (`a` dans son état) ?
fn page_ad(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("a").and_then(|a| a.as_bool()))
        .unwrap_or(false)
}

/// (v377) Dit à la page d'écouter sa vidéo (`scripts::PAGE_JS` : `__mlb_son`).
const LISTEN_JS: &str = "window.__mlb_son=Date.now()";

fn page_playing(json: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return false;
    };
    let t = v.get("t").and_then(|t| t.as_f64()).unwrap_or(-1.0);
    let p = v.get("p").and_then(|p| p.as_bool()).unwrap_or(true);
    t >= 0.0 && !p
}

/// (v398) Où est la vidéo dans la page (`vr` dans son état : gauche, haut, droite, bas, de
/// 0 à 1, sa part visible) : les machines de soirée ne prennent leurs couleurs que là, pas
/// dans les miniatures ni les boutons autour. `None` : la page n'en dit rien (toute la page).
fn page_video(json: &str) -> Option<[f32; 4]> {
    let v = serde_json::from_str::<serde_json::Value>(json).ok()?;
    let a = v.get("vr")?.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut r = [0.0f32; 4];
    for (o, x) in r.iter_mut().zip(a) {
        let x = x.as_f64()? as f32;
        if !x.is_finite() {
            return None;
        }
        *o = x.clamp(0.0, 1.0);
    }
    Some(r)
}

/// (v398) Pour les essais des machines de soirée.
#[cfg(test)]
pub fn tests_page_video(json: &str) -> Option<[f32; 4]> {
    page_video(json)
}

/// (v354) La page est-elle en plein écran (`fs` dans son état) ?
fn page_plein_ecran(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("fs").and_then(|f| f.as_bool()))
        .unwrap_or(false)
}

/// (v401) Le lecteur de YouTube de la page est-il lui-même en plein écran (`fy`, sa classe
/// `ytp-fullscreen`) ? Sans ce champ (autre page), comme la page (`fs`).
fn page_plein_youtube(json: &str) -> bool {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    v.get("fy")
        .and_then(|f| f.as_bool())
        .unwrap_or_else(|| v.get("fs").and_then(|f| f.as_bool()).unwrap_or(false))
}

/// (v354) Une vidéo de YouTube sur son site (`/watch`, pas un Short ni le lecteur) : son
/// numéro.
fn video_youtube_du_site(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let ok = matches!(host.to_ascii_lowercase().as_str(), "www.youtube.com" | "youtube.com" | "m.youtube.com");
    (ok && path.starts_with("watch?")).then(|| crate::watch::video_of(url)).flatten()
}

/// (v391) « Appuyer sur la touche F à la place de l'utilisateur pour mettre la vidéo en plein
/// écran quand on la lance » (le propriétaire, 29/11, 15 h 12). Déjà voulu en v354, mais le
/// jeu n'appuyait qu'une fois, sans regarder si ça avait pris : chez lui, la vidéo restait en
/// petit. Maintenant, dès que la vidéo (pas une pub) joue : au plus tant d'appuis, à tant de
/// secondes d'écart, jusqu'à ce que la page dise être en plein écran. Chaque appui retire
/// d'abord le clavier d'un champ de texte (YouTube y laisse la touche F au champ), puis, si
/// la page n'est toujours pas en plein écran, clique le bouton plein écran du lecteur de
/// YouTube (`PLEIN_SECOURS_JS`).
///
/// (v395) « Ça fonctionne mais pas à tous les coups » (15 h 53) : le focus du navigateur
/// rendu à la page (`focus`) et le clavier au lecteur avant F. (v397) « Peut-être un double
/// clic sur la vidéo au lieu de F, parce que là ça ne fonctionne même plus » (16 h 23) : chaque
/// essai est maintenant un double clic de la souris au milieu du lecteur (`double` : le
/// navigateur demande à la page où est le lecteur, `edge::scripts::LECTEUR_JS`, puis y envoie
/// les évènements de la souris, comme le joueur), qui donne aussi le focus à la page. Plus ni F
/// ni `focus`. Chacun des deux clics met en pause puis relance : pendant `PLEIN_MUET_S`, les
/// états de la page ne vont pas à regarder ensemble (pas de pause ni de reprise données aux
/// autres), et le secours relance la vidéo si elle est restée en pause.
const PLEIN_ESSAIS: u8 = 3;
const PLEIN_ATTENTE_S: f32 = 3.5;
const PLEIN_MUET_S: f32 = 2.5;
/// (v401) « Je ne peux pas scroll ni même mettre la vidéo en plein écran » (17 h 46) : l'image de
/// sa télé (v400) montrait la page normale, alors que la page était en plein écran pour le
/// navigateur. Le double clic partait à l'instant où la vidéo démarrait : le navigateur passait
/// la page en plein écran, mais YouTube ne changeait pas son affichage, et la page restait
/// coincée là (plus de défilement, son bouton plein écran sans effet). Reproduit sur son PC
/// (`--essai-plein-ecran`, 29/11) : double clic à 0,4 s de vidéo, coincée (deux fois sur
/// deux) ; à 1,6 s, une fois sur deux rien ; à 3,5 s et plus, le vrai plein écran (toutes les
/// fois). Le double clic attend maintenant que la vidéo joue depuis tant de secondes.
const PLEIN_APRES_S: f32 = 4.0;
/// (v401) Une page en plein écran sans que le lecteur de YouTube le soit (`fy` faux) depuis tant
/// de secondes : coincée, elle sort du plein écran (`PLEIN_DEFAIRE_JS`), puis un autre essai.
const PLEIN_COINCE_S: f32 = 1.5;
/// (v401) Sortie du plein écran d'une page coincée.
const PLEIN_DEFAIRE_JS: &str = "(()=>{if(document.fullscreenElement)document.exitFullscreen().catch(()=>{});})()";
/// (v400) Une vidéo qui joue sans qu'aucune image en vienne depuis tant de secondes : la
/// capture de son onglet est recréée, au plus toutes les `RECAPTURE_ENCORE_S` secondes.
const RECAPTURE_S: f32 = 3.0;
const RECAPTURE_ENCORE_S: f32 = 10.0;

/// (v400) « Fais des essais réels sur mon PC » : ce que montre un écran 2 puis 6 secondes
/// après le passage de sa page en plein écran, écrit au journal (images reçues du navigateur
/// depuis, lumière de l'image, place du volet et de la recherche) et gardé en image
/// (`logs\tele-plein-2s.png`, `logs\tele-plein-6s.png`, les dernières) : ce que le joueur
/// voit, sans rien lui demander.
struct Cliche {
    id: u32,
    depuis: f32,
    images: u32,
    n: u8,
    pixels: Arc<Vec<u8>>,
    taille: (u32, u32),
    largeur: u32,
    volet: f32,
    recherche: f32,
    page_fs: bool,
}

impl Cliche {
    /// En tâche de fond (l'image se code en PNG sans ralentir le jeu).
    fn enregistrer(self) {
        let _ = std::thread::Builder::new().name("cliché d'écran".into()).spawn(move || {
            let (w, h) = self.taille;
            let (mut somme, mut n) = (0u64, 0u64);
            for p in self.pixels.chunks_exact(4).step_by(5) {
                somme += (u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])) / 3;
                n += 1;
            }
            let lumiere = somme as f32 / n.max(1) as f32;
            let nom = format!("tele-plein-{}.png", if self.n == 0 { "2s" } else { "6s" });
            let chemin = minelib_assets::data_dir().join("logs").join(&nom);
            let complete = w > 0 && h > 0 && self.pixels.len() >= (w * h * 4) as usize;
            let image = complete && {
                let mut img = image::RgbImage::new(w, h);
                for (i, p) in img.pixels_mut().enumerate() {
                    let q = i * 4;
                    *p = image::Rgb([self.pixels[q + 2], self.pixels[q + 1], self.pixels[q]]);
                }
                img.save(&chemin).is_ok()
            };
            log::info!(
                "écrans vidéo : écran {}, {:.1} s après le plein écran : {} images reçues du \
                 navigateur, page en plein écran : {}, image de l'écran {w}×{h} de lumière {lumiere:.0} \
                 (page mise en page à {} px, volet sorti à {:.0} %, recherche à {:.0} %){}",
                self.id,
                self.depuis,
                self.images,
                if self.page_fs { "oui" } else { "non" },
                self.largeur,
                self.volet * 100.0,
                self.recherche * 100.0,
                if image { format!(", image logs\\{nom}") } else { String::new() }
            );
        });
    }
}

/// (v391) Le secours : 1,5 s après le double clic, si la page n'est pas en plein écran, le
/// bouton plein écran du lecteur de YouTube (celui que le joueur cliquerait ; le double clic
/// vient de donner à la page le droit de passer en plein écran). (v397) Il relance la vidéo si
/// elle jouait et que le double clic l'a laissée en pause, et dit au journal du navigateur
/// (`navigateur-sortie.log`) quand la page sort du plein écran (et après combien de temps). La
/// page y dit ce qui a marché, ou l'erreur. (v401) Réussi, c'est le lecteur de YouTube lui-même
/// en plein écran (`ytp-fullscreen`), pas seulement la page : une page en plein écran sans lui
/// est coincée, elle en sort tout de suite (le jeu refera un essai).
const PLEIN_SECOURS_JS: &str = "(()=>{const D=m=>{try{window.chrome.webview.postMessage('__minelib_diag__plein écran : '+m)}catch(e){}};\
const Y=()=>{const p=document.querySelector('#movie_player');return !!(p&&p.classList.contains('ytp-fullscreen'));};\
if(!window.__mlb_fse){window.__mlb_fse=1;document.addEventListener('fullscreenerror',()=>D('refusé par le navigateur'));\
document.addEventListener('fullscreenchange',()=>{if(document.fullscreenElement){window.__mlb_fs0=Date.now();}\
else if(window.__mlb_fs0){D('sorti après '+((Date.now()-window.__mlb_fs0)/1000).toFixed(1)+' s');window.__mlb_fs0=0;}});}\
if(document.fullscreenElement&&!window.__mlb_fs0)window.__mlb_fs0=Date.now();\
setTimeout(()=>{const v=document.querySelector('video');\
if(window.__mlb_jouait&&v&&v.paused&&!v.ended){v.play();D('vidéo relancée après le double clic');}\
if(Y()){D('oui (double clic)');return;}\
if(document.fullscreenElement){D('page en plein écran, mais pas le lecteur de YouTube : coincée, défaite');document.exitFullscreen().catch(()=>{});return;}\
const p=document.querySelector('#movie_player');const b=p&&p.querySelector('.ytp-fullscreen-button');\
if(!b){D('non, pas de bouton plein écran dans la page');return;}\
b.click();setTimeout(()=>D(Y()?'oui (bouton du lecteur)':document.fullscreenElement?'page en plein écran sans le lecteur de YouTube, même avec le bouton':'non, même avec le bouton du lecteur'),800);},1500);})()";

/// (v391) Le plein écran de la vidéo de YouTube lancée sur un onglet : où on en est.
#[derive(Clone, Debug, Default, PartialEq)]
struct Plein {
    /// La vidéo (son numéro) dont on s'occupe.
    video: Option<String>,
    /// Appuis déjà faits (au plus `PLEIN_ESSAIS`).
    essais: u8,
    /// Le temps de voir si l'appui a pris (secondes) avant le suivant.
    dans: f32,
    /// En plein écran pour ce lancement : plus rien (le joueur peut en sortir).
    fait: bool,
    /// `PLEIN_ESSAIS` essais sans plein écran : plus rien (c'est écrit au journal).
    abandon: bool,
    /// (v397) Les états de la page ne vont pas à regarder ensemble pendant tant de secondes
    /// (la pause et la reprise des deux clics du double clic ne sont pas des gestes).
    muet: f32,
    /// (v401) La vidéo joue (pas une pub) au dernier état, et depuis combien de temps.
    joue: bool,
    joue_depuis: f32,
    /// (v401) Au dernier état : la page en plein écran (`fs`) sans que le lecteur de YouTube le
    /// soit (`fy`), et depuis combien de temps.
    coince: bool,
    coince_depuis: f32,
}

/// (v391) Ce qu'il faut faire pour le plein écran, à un état de la page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PleinAct {
    /// N-ième essai : (v397) un double clic au milieu du lecteur, et son secours.
    Appui(u8),
    /// Le lecteur de YouTube est en plein écran (après tant d'appuis ; 0 : il l'était déjà).
    Fait(u8),
    /// Toujours pas en plein écran après `PLEIN_ESSAIS` appuis.
    Abandon,
    Rien,
}

impl Plein {
    /// Un état de la page qui montre la vidéo de YouTube `v` : elle joue (`joue`), une pub
    /// joue (`pub_`), la page est en plein écran (`fs`), le lecteur de YouTube l'est (`fy`).
    fn etat(&mut self, v: &str, joue: bool, pub_: bool, fs: bool, fy: bool) -> PleinAct {
        if self.video.as_deref() != Some(v) {
            *self = Plein {
                video: Some(v.to_string()),
                ..Plein::default()
            };
        }
        let joue = joue && !pub_;
        if !joue {
            self.joue_depuis = 0.0;
        }
        self.joue = joue;
        self.coince = fs && !fy;
        if !self.coince {
            self.coince_depuis = 0.0;
        }
        if self.fait || self.abandon {
            return PleinAct::Rien;
        }
        if fs && fy {
            self.fait = true;
            return PleinAct::Fait(self.essais);
        }
        if !joue || self.coince || self.dans > 0.0 || self.joue_depuis < PLEIN_APRES_S {
            return PleinAct::Rien;
        }
        if self.essais >= PLEIN_ESSAIS {
            self.abandon = true;
            return PleinAct::Abandon;
        }
        self.essais += 1;
        self.dans = PLEIN_ATTENTE_S;
        self.muet = PLEIN_MUET_S;
        PleinAct::Appui(self.essais)
    }

    fn passe(&mut self, dt: f32) {
        self.dans = (self.dans - dt).max(0.0);
        self.muet = (self.muet - dt).max(0.0);
        if self.joue {
            self.joue_depuis += dt;
        }
        if self.coince {
            self.coince_depuis += dt;
        }
    }

    /// (v401) La page est-elle coincée en plein écran depuis `PLEIN_COINCE_S` (à défaire) ?
    /// Une fois : la suite attend l'état d'après.
    fn a_defaire(&mut self) -> bool {
        if self.coince && self.coince_depuis >= PLEIN_COINCE_S {
            self.coince = false;
            self.coince_depuis = 0.0;
            return true;
        }
        false
    }
}

/// (v210) Part de l'écran visible à l'image (0 à 1), à travers `view_proj` : la part de ses
/// points (une grille de 9 × 9) qui tombent dans l'image, devant la caméra. Ce qui le cache
/// (un mur, un joueur) n'est pas compté.
pub fn visible_part(a: &ScreenAnchor, view_proj: glam::Mat4) -> f32 {
    const N: usize = 9;
    let c = Vec3::from(a.center);
    let r = Vec3::from(a.right) * a.size[0];
    let u = Vec3::from(a.up) * a.size[1];
    let mut dedans = 0;
    for i in 0..N {
        for j in 0..N {
            let x = i as f32 / (N - 1) as f32 - 0.5;
            let y = j as f32 / (N - 1) as f32 - 0.5;
            let p = view_proj * (c + r * x + u * y).extend(1.0);
            if p.w > 1e-4 && p.x.abs() <= p.w && p.y.abs() <= p.w {
                dedans += 1;
            }
        }
    }
    dedans as f32 / (N * N) as f32
}

/// (v220) Distance où le rayon (`eye`, `dir`) entre dans la boîte (`min`, `max`), jusqu'à
/// `limit` : la hitbox d'un écran touchée par derrière ou par le côté.
pub fn aim_box(min: Vec3, max: Vec3, eye: Vec3, dir: Vec3, limit: f32) -> Option<f32> {
    let mut near = 0.0f32;
    let mut far = limit;
    for k in 0..3 {
        if dir[k].abs() < 1e-9 {
            if eye[k] < min[k] || eye[k] > max[k] {
                return None;
            }
            continue;
        }
        let (a, b) = ((min[k] - eye[k]) / dir[k], (max[k] - eye[k]) / dir[k]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some(near)
}

/// (v243) Où le regard coupe le plan de l'écran (devant lui, côté image), à toute distance
/// et même hors de l'écran : `x`, `y` en dehors de 0..1. `None` s'il ne le coupe pas.
pub fn ray_uv(a: &ScreenAnchor, eye: Vec3, dir: Vec3) -> Option<[f32; 2]> {
    let c = Vec3::from(a.center);
    let r = Vec3::from(a.right);
    let u = Vec3::from(a.up);
    let n = r.cross(u);
    let denom = dir.dot(n);
    if denom >= -1e-6 {
        return None;
    }
    let t = (c - eye).dot(n) / denom;
    if t <= 0.0 {
        return None;
    }
    let p = eye + dir * t - c;
    Some([p.dot(r) / a.size[0] + 0.5, 0.5 - p.dot(u) / a.size[1]])
}

/// (v257) Distance de l'œil au point de l'écran le plus proche (blocs).
pub fn screen_dist(a: &ScreenAnchor, eye: Vec3) -> f32 {
    let c = Vec3::from(a.center);
    let r = Vec3::from(a.right);
    let u = Vec3::from(a.up);
    let d = eye - c;
    let x = d.dot(r).clamp(-a.size[0] * 0.5, a.size[0] * 0.5);
    let y = d.dot(u).clamp(-a.size[1] * 0.5, a.size[1] * 0.5);
    (d - r * x - u * y).length()
}

pub fn aim(a: &ScreenAnchor, eye: Vec3, dir: Vec3, limit: f32) -> Option<(f32, [f32; 2])> {
    let c = Vec3::from(a.center);
    let r = Vec3::from(a.right);
    let u = Vec3::from(a.up);
    // Face visible : vers le spectateur.
    let n = r.cross(u);
    let denom = dir.dot(n);
    if denom >= -1e-6 {
        return None;
    }
    let t = (c - eye).dot(n) / denom;
    if t <= 0.0 || t > limit {
        return None;
    }
    let p = eye + dir * t - c;
    let x = p.dot(r) / a.size[0] + 0.5;
    let y = 0.5 - p.dot(u) / a.size[1];
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((t, [x, y]))
}

// ----------------------------------------------------------------------------
// L'objet « Écran vidéo » : petite télé en pixel art 16 × 16 (icône et objet en main).
// ----------------------------------------------------------------------------

/// `K` cadre, `S` dalle, `h` reflet, `k` pied. `.` transparent.
const PIXELS: [&str; 16] = [
    "................",
    "................",
    ".KKKKKKKKKKKKKK.",
    ".KSSSSSSSSSSSSK.",
    ".KShhSSSSSSSSSK.",
    ".KShSSSSSSSSSSK.",
    ".KSSSSSSSSSSSSK.",
    ".KSSSSSSSSSSSSK.",
    ".KSSSSSSSSSSSSK.",
    ".KSSSSSSSSSSSSK.",
    ".KKKKKKKKKKKKKK.",
    "......kkkk......",
    ".....kkkkkk.....",
    "................",
    "................",
    "................",
];

/// Pixels pleins : (colonne, ligne, couleur linéaire).
fn pixels() -> impl Iterator<Item = (usize, usize, [f32; 3])> {
    PIXELS.iter().enumerate().flat_map(|(y, row)| {
        row.chars().enumerate().filter_map(move |(x, c)| {
            let srgb: [u8; 3] = match c {
                'K' => [35, 35, 40],
                'S' => [40, 90, 170],
                'h' => [140, 190, 240],
                'k' => [60, 60, 68],
                _ => return None,
            };
            Some((x, y, srgb.map(|v| (v as f32 / 255.0).powf(2.2))))
        })
    })
}

/// Icône dans un emplacement d'inventaire : `size` pixels de côté, centrée.
/// Icône de l'objet écran de taille `screen` : la télé, plus ou moins grande dans la case.
pub fn icon(ui: &mut Ui, cx: f32, cy: f32, size: f32, screen: u8) {
    let k = [0.55, 0.75, 0.9, 1.0][usize::from(screen.min(3))];
    crate::wand::pixel_icon(ui, cx, cy, size * k, pixels());
}

/// Écran tenu en main (objet plat en relief, comme la baguette).
pub fn model(out: &mut Vec<VmVertex>, mvp: Mat4, light: [f32; 3]) {
    crate::wand::pixel_model(out, mvp, light, pixels());
}

// ----------------------------------------------------------------------------
// Ce qu'affichent les écrans : chacun sa page (YouTube), sinon sa mire.
// ----------------------------------------------------------------------------

/// Résolution de la mire (16:9).
const W: u32 = 640;
const H: u32 = 360;
/// Taille des pages du navigateur (16:9).
const PAGE_W: u32 = 1280;
const PAGE_H: u32 = 720;
/// (v492) La taille d'une page, pour le jeu (le doigt qui fait défiler la télé en plein écran).
pub const PAGE_SIZE: (u32, u32) = (PAGE_W, PAGE_H);
/// Page ouverte sur un nouvel écran.
pub const HOME_URL: &str = "https://www.youtube.com/";
/// (v458) En ligne, à l'arrivée dans un monde : le temps au plus qu'une page neuve attend la
/// vidéo partagée de son écran avant de s'ouvrir sur l'accueil (les autres joueurs la donnent
/// dès qu'ils voient arriver le nouveau venu ; un jeu d'avant, à sa prochaine annonce, 2 s au
/// plus : voir `watch::Party::update`).
pub const ATTENTE_VIDEO_S: f32 = 6.0;
/// Script qui met en pause les vidéos et les sons d'une page.
/// (v353) Aussi le lecteur du site de YouTube (pendant une pub, c'est lui qui garde la
/// pause) et celui du site de Dailymotion, dans son cadre (par son API officielle).
const PAUSE_JS: &str = "(()=>{document.querySelectorAll('video,audio').forEach(m=>{if(!m.paused)m.pause();});\
if(window.__mlb)window.__mlb.pauseVideo();\
const p=document.getElementById(location.pathname.startsWith('/shorts/')?'shorts-player':'movie_player');if(p&&p.pauseVideo)p.pauseVideo();\
const D=window.dailymotion;if(D&&D.getPlayer&&/(^|\\.)dailymotion\\.com$/.test(location.hostname))D.getPlayer().then(x=>x.pause()).catch(()=>{});})()";

/// (v353) Le lecteur de la page : celui du jeu (`__mlb`, `lecteur.html`), sinon celui du site
/// de YouTube (un Short, une vidéo) ; et sa balise vidéo.
const LECTEUR_DE_LA_PAGE: &str = "const p=window.__mlb||document.getElementById(location.pathname.startsWith('/shorts/')?'shorts-player':'movie_player');\
const v=(p&&p.querySelector&&p.querySelector('video'))||document.querySelector('video');\
const D=window.dailymotion;const dm=D&&D.getPlayer&&/(^|\\.)dailymotion\\.com$/.test(location.hostname);";

/// (v353) Entrée sur un écran visé : la vidéo en pause ou relancée, comme Espace sur
/// YouTube.
pub const TOGGLE_JS: &str = "(()=>{const p=window.__mlb||document.getElementById(location.pathname.startsWith('/shorts/')?'shorts-player':'movie_player');\
const v=(p&&p.querySelector&&p.querySelector('video'))||document.querySelector('video');\
const D=window.dailymotion;const dm=D&&D.getPlayer&&/(^|\\.)dailymotion\\.com$/.test(location.hostname);\
if(p&&p.getPlayerState){const s=p.getPlayerState();if(s===1||s===3)p.pauseVideo();else p.playVideo();return;}\
if(dm){D.getPlayer().then(x=>x.getState().then(s=>{if(s.playerIsPlaying)x.pause();else x.play();})).catch(()=>{});return;}\
if(v){if(v.paused)v.play().catch(()=>{});else v.pause();}})()";

/// (v353) Les flèches gauche et droite sur un écran visé : la vidéo reculée ou avancée de
/// `d` secondes (jamais au-delà de sa fin).
pub fn seek_by_js(d: f32) -> String {
    format!(
        "(()=>{{const d={d:.1};{LECTEUR_DE_LA_PAGE}\
         if(p&&p.getCurrentTime&&p.seekTo){{let t=+p.getCurrentTime()+d;const du=p.getDuration?+p.getDuration():-1;\
         if(du>0)t=Math.min(t,du-0.5);p.seekTo(Math.max(0,t),true);return;}}\
         if(dm){{D.getPlayer().then(x=>x.getState().then(s=>x.seek(Math.max(0,(s.videoTime||0)+d)))).catch(()=>{{}});return;}}\
         if(v){{const du=isFinite(v.duration)?v.duration:1e9;v.currentTime=Math.max(0,Math.min(v.currentTime+d,du-0.5));}}}})()"
    )
}

/// (v353) Le volume `v` (0 à 1) donné à la vidéo de la page : le lecteur du jeu ou celui du
/// site de YouTube (en pour cent), le lecteur du site de Dailymotion (son API), sinon les
/// balises vidéo et audio de la page.
pub fn volume_js(v: f32) -> String {
    let v = v.clamp(0.0, 1.0);
    let pct = (v * 100.0).round() as u32;
    format!(
        "(()=>{{const w={v:.2};{LECTEUR_DE_LA_PAGE}\
         if(p&&p.setVolume){{p.setVolume({pct});if(p.unMute&&w>0)p.unMute();}}\
         else document.querySelectorAll('video,audio').forEach(m=>{{m.volume=w;}});\
         if(dm)D.getPlayer().then(x=>{{if(x.setVolume)x.setVolume(w);}}).catch(()=>{{}});}})()"
    )
}

/// (v210) Lecture automatique permise sur la page du lecteur de l'écran regardé.
/// (v246) Et sur un Short du site, en ligne : le Short de l'écran regardé se lance.
const REGARDE_JS: &str =
    "(()=>{if(window.__mlb)window.__mlb.regarde();else if(window.__mlb_short)window.__mlb_short();})()";
/// (v210) Un écran est « regardé » (sa vidéo démarre seule) s'il est visé et visible à
/// plus de moitié ; l'accord lui est redonné tant qu'il l'est (une page qui se recharge).
const REGARDE_PART: f32 = 0.5;
const REGARDE_S: f32 = 1.0;
/// Durée de l'onde qui montre un appui (secondes).
const RIPPLE_S: f32 = 0.35;
/// Durée d'un tour de la barre de progression de la mire (secondes).
const LOOP_S: f32 = 20.0;

/// Adresse à ouvrir pour `/yt <texte>` : rien → l'accueil de YouTube ; une adresse web →
/// elle-même ; sinon une recherche YouTube.
pub fn youtube_url(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return HOME_URL.to_string();
    }
    if q.starts_with("https://") || q.starts_with("http://") {
        return q.to_string();
    }
    let mut enc = String::new();
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                enc.push(b as char)
            }
            b' ' => enc.push('+'),
            _ => enc.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://www.youtube.com/results?search_query={enc}")
}

/// Point de la page (pixels) sous le point `uv` de l'écran.
fn page_point(uv: [f32; 2]) -> (i32, i32) {
    let x = (uv[0].clamp(0.0, 1.0) * PAGE_W as f32) as i32;
    let y = (uv[1].clamp(0.0, 1.0) * PAGE_H as f32) as i32;
    (x.min(PAGE_W as i32 - 1), y.min(PAGE_H as i32 - 1))
}

/// Répétition d'une touche tenue (comme dans le tchat) : vrai à l'appui, puis toutes les
/// 35 ms après 0,4 s. `state` : touche répétée et temps écoulé.
pub fn key_repeat(
    state: &mut Option<(minelib_platform::KeyCode, f32)>,
    input: &minelib_platform::Input,
    k: minelib_platform::KeyCode,
    dt: f32,
) -> bool {
    if input.pressed(k) {
        *state = Some((k, -0.4));
        return true;
    }
    match state {
        Some((rk, t)) if *rk == k && input.held(k) => {
            *t += dt;
            if *t >= 0.035 {
                *t = 0.0;
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Le navigateur reste lancé tant de secondes sans écran (des écrans qui disparaissent
/// puis reviennent, comme ceux des autres joueurs, ne le relancent pas).
const IDLE_STOP_S: f32 = 120.0;
/// Attente avant de relancer un navigateur arrêté, et lancements ratés de suite au plus.
const RETRY_S: f32 = 2.0;
const MAX_FAILURES: u32 = 4;
/// (v529) Une télé sans image de sa page depuis ce temps (secondes) dit pourquoi
/// (`Displays::sans_page`).
const SANS_PAGE_S: f32 = 8.0;

/// (v529) « Toujours pas de navigateur sur l'écran » (Viendax, 13 décembre, sur l'iPhone, sans
/// journal à envoyer) : le dernier souci du navigateur des écrans d'un téléphone (`edge::ios`,
/// `edge::android`, `Browser::start_mobile`), dit sous le réticule quand une télé regardée n'a
/// pas d'image (`Displays::sans_page`). Effacé à la première image d'une page.
static SOUCI_NAVIGATEUR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// (v529) Le navigateur des écrans d'un téléphone a un souci (`SOUCI_NAVIGATEUR`). (Sur PC,
/// seulement les essais s'en servent.)
#[cfg_attr(
    not(any(target_os = "android", target_os = "ios", test)),
    allow(dead_code)
)]
pub fn souci_navigateur(texte: impl Into<String>) {
    if let Ok(mut s) = SOUCI_NAVIGATEUR.lock() {
        *s = Some(texte.into());
    }
}

/// (v529) Une page a donné une image : plus de souci à dire.
pub fn souci_navigateur_fini() {
    if let Ok(mut s) = SOUCI_NAVIGATEUR.lock() {
        *s = None;
    }
}

fn souci_du_navigateur() -> Option<String> {
    SOUCI_NAVIGATEUR.lock().ok().and_then(|s| s.clone())
}
/// Sessions du navigateur essayées au plus (`cef-cache`, `cef-cache-2`…) : une session
/// ne sert qu'à un navigateur à la fois, et un autre jeu ouvert peut tenir la première.
const MAX_CACHES: u32 = 4;

/// Pages ouvertes en même temps au plus (les écrans les plus en vue) : chaque page est un
/// onglet de Chromium (une centaine de Mo de mémoire, du calcul). Les autres écrans
/// gardent leur dernière image, assombrie (en veille), sans son.
pub const MAX_PAGES: usize = 8;
/// Images par seconde des pages, selon ce que voit le joueur (voir `Displays::schedule`) :
/// l'écran regardé (ou, sans écran regardé, le plus proche à moins de `NEAR_60` blocs) ;
/// jusqu'à `MAX_30` autres écrans en vue à moins de `NEAR_30` blocs ; les autres en vue ;
/// ceux qu'on ne voit pas (derrière soi, de dos), qui gardent leur son.
/// (v243) Après un clic dans une page, temps pendant lequel un champ de texte peut prendre
/// le clavier (son focus arrive du navigateur jusqu'à une demi-seconde après).
const TYPING_AFTER_CLICK: f32 = 1.5;
/// (v243) Après Entrée dans un champ, il perd le focus au bout de ce temps (la touche est
/// arrivée à la page avant).
const BLUR_AFTER_ENTER: f32 = 0.25;

pub const FPS_LOOKED: i32 = 60;
pub const FPS_NEAR: i32 = 30;
pub const FPS_SEEN: i32 = 10;
pub const FPS_HIDDEN: i32 = 2;
/// (v398) Un écran que suivent des machines de soirée, même hors de la vue du joueur : leurs
/// couleurs suivent sa vidéo. (v404) « En direct » : 30 images par seconde (10 avant), chacune
/// regardée (`machines::VideoColors`).
pub const FPS_FOLLOWED: i32 = 30;
const NEAR_60: f32 = 16.0;
/// (v243) Écrans qui jouent une vidéo et qu'on voit, gardés à 60 images/s sans être visés.
const MAX_PLAYING_60: usize = 2;
/// (v243) Une baisse d'images par seconde n'est appliquée qu'au bout de ce temps.
const LOWER_AFTER: f32 = 1.5;
const NEAR_30: f32 = 32.0;
const MAX_30: usize = 3;
/// Images par seconde d'un onglet tant que `schedule` ne l'a pas réglé.
const FPS_DEFAULT: i32 = 30;

/// Un écran tel que le voit le joueur (pour `Displays::schedule`).
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    pub id: u32,
    /// Distance de l'œil au centre de l'écran (blocs).
    pub dist: f32,
    /// Devant le joueur et vu de face.
    pub visible: bool,
}

/// Navigateurs arrêtés qui se ferment encore. Un nouveau n'est lancé qu'après eux : il
/// prendrait leur session (`cef-cache`), encore tenue, et ne démarrerait pas.
static CLOSING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Ce qu'affichent les écrans : chacun a son onglet dans le navigateur (programme
/// `minelib-browser`, Chromium) s'il est installé, sinon sa mire animée. Tactiles.
///
/// Le navigateur est lancé avec le premier écran et reste lancé 2 minutes après le
/// dernier. Un navigateur arrêté (plantage, flux abîmé) est relancé ; ses pages sont
/// rouvertes. Pendant le chargement, les écrans montrent qu'ils chargent.
pub struct Displays {
    /// Navigateur lancé.
    browser: Option<Browser>,
    /// Pas de navigateur installé (dossier « cef ») : mires, sans le chercher de nouveau.
    absent: bool,
    /// Lancements ratés de suite, et attente avant le prochain essai (secondes).
    failures: u32,
    retry_in: f32,
    /// (v398) Prochain coup d'œil à `logs\essai-plein-ecran.demande` (secondes).
    essai_dans: f32,
    /// Session du navigateur : 0 pour `cef-cache`, n pour `cef-cache-<n+1>`.
    cache: u32,
    /// Depuis combien de temps il n'y a plus d'écran (secondes).
    idle: f32,
    /// Un onglet par écran, par numéro d'écran.
    tabs: std::collections::HashMap<u32, Tab>,
    /// États rapportés par les pages depuis le dernier `take_states` (regarder ensemble).
    states: Vec<(u32, String)>,
    /// (v377) Le son des vidéos depuis le dernier `take_sounds` (machines de soirée).
    sounds: Vec<(u32, [u8; 3])>,
    /// Volume du son des écrans (Paramètres → Son), donné au navigateur.
    volume: f32,
    /// (v205) Filtrage des pages : `blanche` (YouTube, Google et les sites pour enfants),
    /// `noire` (tout sauf les sites filtrés) ou, en ligne, `en_ligne` (v208 : la liste
    /// blanche, sans connexion à un compte, dans une session à part dont les cookies sont
    /// effacés à chaque lancement). Changer de mode relance le navigateur.
    filtre: &'static str,
    /// Pages refusées depuis le dernier `take_blocked` : (écran, raison).
    blocked: Vec<(u32, u8)>,
    /// (v253) Ordres des pages depuis le dernier `take_orders` : (écran, JSON, (v257) venu
    /// de la recherche à côté).
    orders: Vec<(u32, String, bool)>,
    /// (v492) Ce que les boutons du volet demandent au jeu (l'écran, quoi).
    jeu: Vec<(u32, Jeu)>,
    /// (v210) Écran regardé (lecture automatique permise, un seul à la fois), et temps
    /// avant de lui redonner l'accord.
    regarde: Option<u32>,
    regarde_in: f32,
    /// (v353) Son de tous les écrans coupé chez soi (le menu en ligne).
    muet: bool,
    /// (v398) Les écrans que suivent des machines de soirée (`follow`) : assez d'images par
    /// seconde même hors de la vue du joueur, pour leurs couleurs.
    followed: Vec<u32>,
    /// (v444) Le volume des flèches de chaque propriétaire de télés (son pseudo en minuscules ;
    /// soi pour ses propres télés), de 0 à 1 : toutes ses télés l'ont (voir `change_volume`).
    volumes: std::collections::HashMap<String, f32>,
    /// (v444) Où ces volumes sont gardés pour ce joueur (`comptes\<pseudo>.teles`), et dans
    /// combien de temps les y écrire (secondes ; aucun : rien à écrire).
    volumes_fichier: Option<std::path::PathBuf>,
    volumes_a_ecrire: Option<f32>,
    /// (v444) Le joueur de ces volumes (`volumes_de`).
    volumes_moi: Option<String>,
    /// (v458) En ligne, à l'arrivée dans un monde : une page neuve attend la vidéo partagée au
    /// plus tant de secondes encore avant de s'ouvrir sur l'accueil de YouTube (voir
    /// [`Displays::attends_la_video`]) ; et depuis combien de temps elle attend.
    retenue: f32,
    retenue_depuis: f32,
}

/// (v444) Volumes gardés par fichier au plus (pseudos de propriétaires).
const MAX_VOLUMES: usize = 512;
/// (v444) Après le dernier changement, le temps avant d'écrire les volumes (une touche tenue
/// en change plusieurs par seconde).
const VOLUMES_ECRITS_APRES_S: f32 = 0.5;

/// (v444) Le fichier des volumes des télés du joueur `moi` (son pseudo ; « solo » sans compte),
/// à côté de ses autres fichiers de compte.
pub fn fichier_des_volumes(moi: &str) -> std::path::PathBuf {
    let nom: String = moi
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .take(64)
        .collect();
    let nom = if nom.is_empty() { "solo".to_string() } else { nom };
    minelib_assets::data_dir().join("comptes").join(format!("{nom}.teles"))
}

/// (v444) Les volumes d'un fichier `pseudo=pour cent` (lignes `#` ignorées, valeurs bornées).
fn lire_volumes(texte: &str) -> std::collections::HashMap<String, f32> {
    let mut v = std::collections::HashMap::new();
    for ligne in texte.lines() {
        let ligne = ligne.trim();
        if ligne.starts_with('#') {
            continue;
        }
        let Some((qui, pct)) = ligne.split_once('=') else { continue };
        let qui = qui.trim().to_lowercase();
        let Ok(pct) = pct.trim().parse::<f32>() else { continue };
        if qui.is_empty() || qui.len() > 64 || !pct.is_finite() || v.len() >= MAX_VOLUMES {
            continue;
        }
        v.insert(qui, (pct / 5.0).round().clamp(0.0, 20.0) / 20.0);
    }
    v
}

/// (v444) Le texte du fichier des volumes (trié, pour qu'il ne change pas sans raison).
fn ecrire_volumes(v: &std::collections::HashMap<String, f32>) -> String {
    let mut l: Vec<(&String, &f32)> = v.iter().collect();
    l.sort_by(|a, b| a.0.cmp(b.0));
    let mut t = String::from(
        "# Volume des télés de chaque joueur (flèches haut et bas sur une télé), pour ce compte\n",
    );
    for (qui, vol) in l.into_iter().take(MAX_VOLUMES) {
        t.push_str(&format!("{qui}={:.0}\n", vol * 100.0));
    }
    t
}

impl Drop for Displays {
    /// (v444) Les volumes des télés pas encore écrits le sont (la partie se ferme).
    fn drop(&mut self) {
        self.ecrit_volumes();
    }
}

/// (v398) La dernière image de la page d'un écran, pour les couleurs des machines
/// (`Displays::video_frame`).
pub struct VideoFrame<'a> {
    /// Change à chaque nouvelle image de la page.
    pub version: u64,
    pub size: (u32, u32),
    /// BGRA, sans le volet, la recherche à côté ni la veille.
    pub pixels: &'a [u8],
    /// Où est sa vidéo (gauche, haut, droite, bas, de 0 à 1) ; `None` : on ne sait pas.
    pub video: Option<[f32; 4]>,
}

impl Displays {
    pub fn new() -> Self {
        Self {
            browser: None,
            absent: false,
            failures: 0,
            retry_in: 0.0,
            essai_dans: 5.0,
            cache: 0,
            idle: 0.0,
            tabs: std::collections::HashMap::new(),
            states: Vec::new(),
            sounds: Vec::new(),
            volume: 0.5,
            filtre: "blanche",
            blocked: Vec::new(),
            orders: Vec::new(),
            jeu: Vec::new(),
            regarde: None,
            regarde_in: 0.0,
            muet: false,
            followed: Vec::new(),
            volumes: std::collections::HashMap::new(),
            volumes_fichier: None,
            volumes_a_ecrire: None,
            volumes_moi: None,
            retenue: 0.0,
            retenue_depuis: 0.0,
        }
    }

    /// (v210) L'écran regardé : visé et visible à plus de moitié (`part`, voir
    /// [`visible_part`]). Seule la page du lecteur de cet écran-là peut lancer sa vidéo
    /// d'elle-même ; les autres attendent un clic dans leur lecteur. Les règles du lecteur
    /// officiel de YouTube : un seul lecteur en lecture automatique à la fois, et seulement
    /// s'il est visible à plus de moitié.
    pub fn look(&mut self, aimed: Option<(u32, f32)>, dt: f32) {
        let id = aimed.filter(|a| a.1 > REGARDE_PART).map(|a| a.0);
        if id != self.regarde {
            self.regarde = id;
            self.regarde_in = 0.0;
        }
        let Some(id) = id else {
            return;
        };
        self.regarde_in -= dt;
        if self.regarde_in > 0.0 {
            return;
        }
        self.regarde_in = REGARDE_S;
        if self
            .tabs
            .get(&id)
            .is_some_and(|t| crate::watch::is_player(&t.addr) || crate::watch::is_short(&t.addr))
        {
            self.eval(id, REGARDE_JS);
        }
    }

    /// (v205) Le mode de filtrage des pages (`blanche` ou `noire`). Le navigateur est
    /// relancé s'il change, le filtre étant chargé à son lancement.
    pub fn set_filter(&mut self, mode: &'static str) {
        if self.filtre == mode {
            return;
        }
        log::info!("écrans vidéo : filtrage des pages en liste {mode}");
        self.filtre = mode;
        // (v529) Sur téléphone, « pas de pages » venait du contenu du jeu (tout public, 12 ans) :
        // un autre contenu peut en avoir (avant, il fallait relancer le jeu).
        if cfg!(any(target_os = "android", target_os = "ios")) {
            self.absent = false;
            self.failures = 0;
        }
        // Son `Drop` lui demande de quitter.
        self.browser = None;
        for tab in self.tabs.values_mut() {
            tab.opened = false;
            if let Some(c) = tab.cote.as_mut() {
                c.opened = false;
            }
            if let Some(v) = tab.volet.as_mut() {
                v.opened = false;
            }
        }
    }

    /// (v243) Le curseur et l'onde d'un appui de l'écran `id`, pour le shader (voir
    /// `ScreenAnchor::cursor` et `ripple`).
    pub fn marks(&self, id: u32) -> ([f32; 4], [f32; 4]) {
        let Some(t) = self.tabs.get(&id) else {
            return ([0.0; 4], [0.0, 0.0, -1.0, 0.0]);
        };
        let editing = t.editing || t.cote.as_ref().is_some_and(|c| c.editing);
        let cursor = t.cursor.map_or([0.0; 4], |c| {
            [c[0], c[1], if editing { 2.0 } else { 1.0 }, 0.0]
        });
        let ripple = t.ripple.map_or([0.0, 0.0, -1.0, 0.0], |(uv, age)| {
            [uv[0], uv[1], (age / RIPPLE_S).clamp(0.0, 1.0), 0.0]
        });
        (cursor, ripple)
    }

    /// (v213) La page précédente de cet écran (bouton retour, v289 : du volet), ou la
    /// suivante (`forward`). Un bouton grisé ne fait rien.
    pub fn history(&mut self, id: u32, forward: bool) {
        let bit = if forward { 2 } else { 1 };
        if !self.tabs.get(&id).is_some_and(|t| t.opened && t.history & bit != 0) {
            return;
        }
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("{} {id}", if forward { "forward" } else { "back" }));
        }
    }

    /// Les pages refusées depuis la dernière fois : (écran, raison) — voir `filtre::Refus`
    /// du navigateur.
    pub fn take_blocked(&mut self) -> Vec<(u32, u8)> {
        std::mem::take(&mut self.blocked)
    }

    /// (v253) Les ordres des pages depuis la dernière fois : (écran, JSON, venu de la
    /// recherche à côté) — vidéo cliquée sur le site de YouTube, vidéo retirée de la file
    /// d'attente (voir `watch::Party::order`).
    pub fn take_orders(&mut self) -> Vec<(u32, String, bool)> {
        std::mem::take(&mut self.orders)
    }

    /// (v492) Ce que les boutons du volet ont demandé au jeu depuis la dernière fois.
    pub fn take_jeu(&mut self) -> Vec<(u32, Jeu)> {
        std::mem::take(&mut self.jeu)
    }

    /// (v492) L'écran qui est en plein écran (`None` : aucun) : son volet montre le bouton du
    /// tchat et celui qui en sort.
    pub fn set_plein(&mut self, id: Option<u32>) {
        for (i, tab) in self.tabs.iter_mut() {
            tab.grand = id == Some(*i);
        }
    }

    /// (v257) Ouvre (`on`) ou ferme la recherche à côté du lecteur de l'écran `id` (le bouton
    /// de la file). Fermée, elle rentre sous la file, puis son onglet est fermé.
    /// (v265) `site` : où chercher (`yt`, `dm`, `vm`) ; `None` : la fermer. (v353) Un site
    /// demandé s'ouvre toujours sur sa page d'accueil, même s'il était déjà là.
    pub fn recherche(&mut self, id: u32, site: Option<&'static str>) {
        let bid = self.cote_bid(id);
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        // (v353) Un bouton de site mène toujours à sa page d'accueil (demande du propriétaire :
        // « si je clique sur YouTube, même si je suis déjà sur YouTube, tu recharges YouTube
        // dans le navigateur de la playlist »).
        let accueil = |s: &str| {
            SITES_RECHERCHE
                .iter()
                .find(|(c, _)| *c == s)
                .map_or(RECHERCHE_VIDEO, |(_, u)| *u)
                .to_string()
        };
        match (site, tab.cote.is_some()) {
            (None, true) => {
                if let Some(c) = tab.cote.as_mut() {
                    c.voulue = false;
                    c.fermee = 0.0;
                }
            }
            (None, false) => return,
            (Some(s), false) => {
                tab.cote = Some(Cote::new(bid, s, &accueil(s)));
            }
            (Some(s), true) => {
                let url = accueil(s);
                if let Some(c) = tab.cote.as_mut() {
                    c.site = s;
                    c.url.clone_from(&url);
                    c.change = Some(url);
                    c.voulue = true;
                    c.fermee = 0.0;
                }
            }
        }
        log::info!(
            "écrans vidéo : écran {id}, recherche à côté {}",
            site.map_or("fermée".to_string(), |s| format!("ouverte ({s})"))
        );
    }

    /// (v257) Un numéro d'onglet libre pour la recherche de l'écran `id`.
    fn cote_bid(&self, id: u32) -> u32 {
        self.bid_libre(id, COTE_BID)
    }

    /// (v289) Un numéro d'onglet libre pour un onglet à part de l'écran `id` (sa recherche,
    /// son volet) : celui de l'écran mêlé à `mele`, ou le suivant libre.
    fn bid_libre(&self, id: u32, mele: u32) -> u32 {
        let pris = |b: u32| {
            self.tabs.contains_key(&b)
                || self.tabs.values().any(|t| {
                    t.cote.as_ref().is_some_and(|c| c.bid == b)
                        || t.volet.as_ref().is_some_and(|v| v.bid == b)
                })
        };
        let mut b = id ^ mele;
        while pris(b) {
            b = b.wrapping_add(1);
        }
        b
    }

    /// (v289) La playlist de chaque écran (regarder ensemble) et si l'on est en ligne : le
    /// volet les montre. (v291) `liste` : les vues, celle en cours, celles à suivre, et si
    /// celle en cours est en pause ; (v302) ou finie.
    pub fn set_files<'a>(
        &mut self,
        en_ligne: bool,
        liste: impl Fn(u32) -> Option<crate::watch::Liste<'a>>,
    ) {
        for (id, tab) in self.tabs.iter_mut() {
            tab.en_ligne = en_ligne;
            let Some(l) = liste(*id) else {
                tab.file.clear();
                tab.pos = None;
                tab.pause = false;
                tab.fini = false;
                continue;
            };
            // (v441) Plus rien en cours (`l.id` vide) : la playlist n'a que les vues, et le
            // rang de celle en cours est juste après elles (hors de la liste).
            let (lus, cur, queue) = (l.lus, (!l.id.is_empty()).then_some(l.id), l.queue);
            tab.pause = l.pause;
            tab.fini = l.fini;
            let pareil = tab.pos == Some(lus.len())
                && tab
                    .file
                    .iter()
                    .map(String::as_str)
                    .eq(lus.iter().map(String::as_str).chain(cur).chain(queue.iter().map(String::as_str)));
            if !pareil {
                tab.file.clear();
                tab.file.extend(lus.iter().cloned());
                tab.file.extend(cur.map(str::to_string));
                tab.file.extend(queue.iter().cloned());
                tab.pos = Some(lus.len());
            }
        }
    }

    /// Volume du son de tous les écrans (0 à 1). (v213) Il ne touche plus aux pages : le
    /// navigateur règle le volume de ses propres sons dans Windows (`volume`), et le lecteur
    /// de YouTube reste à fond. Un script toutes les deux secondes sur chaque page, qui
    /// redonnait aussi son volume au lecteur, faisait de petites coupures.
    pub fn set_volume(&mut self, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if (v - self.volume).abs() > 1e-4 {
            self.volume = v;
            if let Some(b) = self.browser.as_mut().filter(|_| !self.muet) {
                b.send(&format!("volume 0 {}", volume_pct(v)));
            }
        }
    }

    /// (v353) Le son de tous les écrans coupé (`on`) ou rendu, chez soi seulement : le menu
    /// en ligne (une pause partirait chez les autres ; la vidéo continue pour tous).
    pub fn couper_son(&mut self, on: bool) {
        if self.muet == on {
            return;
        }
        self.muet = on;
        let pct = if on { 0 } else { volume_pct(self.volume) };
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("volume 0 {pct}"));
        }
    }

    /// Les écrans montrés (leurs numéros) : un onglet pour chaque nouveau, fermé pour
    /// chaque écran retiré. Le navigateur est lancé s'il y a des écrans.
    pub fn sync(&mut self, ids: &[u32]) {
        if !ids.is_empty() {
            self.idle = 0.0;
            self.launch();
        }
        let gone: Vec<u32> = self
            .tabs
            .keys()
            .copied()
            .filter(|id| !ids.contains(id))
            .collect();
        for id in gone {
            if let Some(tab) = self.tabs.remove(&id) {
                if let (true, Some(b)) = (tab.opened, self.browser.as_mut()) {
                    b.send(&format!("close {id}"));
                }
                if let (Some(c), Some(b)) = (tab.cote.as_ref(), self.browser.as_mut()) {
                    if c.opened {
                        b.send(&format!("close {}", c.bid));
                    }
                }
                if let (Some(v), Some(b)) = (tab.volet.as_ref(), self.browser.as_mut()) {
                    if v.opened {
                        b.send(&format!("close {}", v.bid));
                    }
                }
            }
        }
        for &id in ids {
            if !self.tabs.contains_key(&id) {
                // Sa page s'ouvre au prochain `update` (si l'écran est assez en vue).
                let awake = self.tabs.values().filter(|t| t.want_awake).count() < MAX_PAGES;
                let mut tab = Tab::new(HOME_URL);
                tab.want_awake = awake;
                self.tabs.insert(id, tab);
            }
        }
    }

    /// Ce que voit le joueur : chaque écran montré (`seen`) et celui sous le réticule
    /// (`looked`). Les `MAX_PAGES` écrans les plus en vue (le regardé, puis ceux en vue,
    /// puis les autres, du plus proche au plus loin) gardent leur page ouverte ; les autres
    /// passent en veille. Images par seconde : `FPS_LOOKED` pour l'écran regardé à moins
    /// de 48 blocs (sans écran regardé, le plus proche en vue à moins de `NEAR_60`), puis
    /// `FPS_NEAR` pour `MAX_30` écrans en vue à moins de `NEAR_30`, `FPS_SEEN` pour les
    /// autres en vue, `FPS_HIDDEN` pour ceux qu'on ne voit pas.
    pub fn schedule(&mut self, seen: &[Seen], looked: Option<u32>) {
        let mut order: Vec<&Seen> = seen.iter().filter(|s| self.tabs.contains_key(&s.id)).collect();
        order.sort_by(|a, b| {
            let key = |s: &Seen| (Some(s.id) != looked, !s.visible);
            key(a).cmp(&key(b)).then(a.dist.total_cmp(&b.dist))
        });
        let mut top = looked.filter(|l| order.iter().any(|s| s.id == *l && s.dist <= 48.0));
        if top.is_none() {
            top = order
                .iter()
                .find(|s| s.visible && s.dist <= NEAR_60)
                .map(|s| s.id);
        }
        let mut near = 0;
        let mut playing = 0;
        for (rank, s) in order.iter().enumerate() {
            // (v243) Une vidéo qui joue sur un écran qu'on voit : 60 images/s même sans
            // le viser (à 30, l'image d'une vidéo saccadait).
            let joue = s.visible
                && s.dist <= 48.0
                && playing < MAX_PLAYING_60
                && self.tabs.get(&s.id).is_some_and(|t| t.playing);
            if joue && Some(s.id) != top {
                playing += 1;
            }
            let fps = if Some(s.id) == top || joue {
                FPS_LOOKED
            } else if s.visible && s.dist <= NEAR_30 && near < MAX_30 {
                near += 1;
                FPS_NEAR
            } else if s.visible {
                FPS_SEEN
            } else {
                FPS_HIDDEN
            };
            // (v398) Suivi par des machines : assez d'images pour leurs couleurs.
            let fps = if self.followed.contains(&s.id) {
                fps.max(FPS_FOLLOWED)
            } else {
                fps
            };
            if let Some(tab) = self.tabs.get_mut(&s.id) {
                let awake = rank < MAX_PAGES;
                if tab.want_awake != awake {
                    tab.want_awake = awake;
                    tab.dirty = true;
                }
                tab.want_fps = fps;
            }
        }
    }

    /// Amène le navigateur à ce que veulent les onglets : pages ouvertes ou fermées
    /// (veille), images par seconde.
    fn apply(&mut self) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        // (v458) À l'arrivée en ligne, une page neuve n'ouvre pas l'accueil tout de suite : la
        // vidéo partagée de son écran va arriver (voir `Displays::attends_la_video`).
        let retenue = self.retenue > 0.0;
        for (id, tab) in self.tabs.iter_mut() {
            if tab.want_awake && !tab.opened && !(retenue && tab.url == HOME_URL) {
                b.send(&format!("open {id} {}", tab.url));
                tab.opened = true;
                tab.fps_sent = FPS_DEFAULT;
                tab.sent = None;
                tab.largeur = PAGE_W;
            } else if !tab.want_awake && tab.opened {
                b.send(&format!("close {id}"));
                tab.opened = false;
                tab.editing = false;
                tab.scroll = 0;
            }
            // (v293) Un Short ne passe pas sous le volet : sa page se met en page à sa droite
            // (le jeu la décale d'autant, voir `Tab::coller`). (v294) Toute page, Twitch
            // comme les autres sites ; le lecteur se décale lui-même.
            let largeur = tab.largeur_voulue();
            if tab.opened && largeur != tab.largeur {
                b.send(&format!("largeur {id} {largeur}"));
                tab.largeur = largeur;
            }
            // (v243) Une hausse tout de suite, une baisse après `LOWER_AFTER`.
            let lower = tab.want_fps < tab.fps_sent && tab.lower_for < LOWER_AFTER;
            if tab.opened && tab.want_fps != tab.fps_sent && !lower {
                b.send(&format!("fps {id} {}", tab.want_fps));
                tab.fps_sent = tab.want_fps;
            }
            // (v257) La recherche à côté vit avec la page de l'écran (en veille avec elle), à
            // sa taille ; cachée (la file partie), elle ne se redessine presque plus.
            if let Some(c) = tab.cote.as_mut() {
                if tab.opened && !c.opened {
                    b.send(&format!("cote {} {COTE_W} {PAGE_H}", c.bid));
                    b.send(&format!("open {} {}", c.bid, c.url));
                    c.change = None;
                    c.opened = true;
                    c.fps_sent = FPS_DEFAULT;
                    c.sent = None;
                } else if !tab.opened && c.opened {
                    b.send(&format!("close {}", c.bid));
                    c.opened = false;
                    c.editing = false;
                    c.scroll = 0;
                }
                // (v265) Un autre site demandé : son onglet y va.
                if let Some(url) = c.change.take().filter(|_| c.opened) {
                    b.send(&format!("open {} {url}", c.bid));
                }
                let fps = if tab.panel_open { tab.fps_sent.max(FPS_NEAR) } else { FPS_HIDDEN };
                if c.opened && fps != c.fps_sent {
                    b.send(&format!("fps {} {fps}", c.bid));
                    c.fps_sent = fps;
                }
            }
            // (v289) Le volet aussi vit avec la page de l'écran, à sa taille.
            if let Some(v) = tab.volet.as_mut() {
                if tab.opened && !v.opened {
                    b.send(&format!("cote {} {VOLET_W} {PAGE_H}", v.bid));
                    b.send(&format!("open {} {}", v.bid, crate::edge::scripts::VOLET));
                    v.opened = true;
                    v.fps_sent = FPS_DEFAULT;
                    v.sent = None;
                    v.etat = None;
                } else if !tab.opened && v.opened {
                    b.send(&format!("close {}", v.bid));
                    v.opened = false;
                    v.scroll = 0;
                }
                let fps = if tab.panel_open { tab.fps_sent.max(FPS_NEAR) } else { FPS_HIDDEN };
                if v.opened && fps != v.fps_sent {
                    b.send(&format!("fps {} {fps}", v.bid));
                    v.fps_sent = fps;
                }
            }
        }
    }

    /// Lance le navigateur s'il ne l'est pas (après la fermeture de celui d'avant, et pas
    /// tout de suite après un lancement raté). Les pages des écrans y sont ouvertes.
    fn launch(&mut self) {
        if self.browser.is_some()
            || !self.available()
            || self.retry_in > 0.0
            || CLOSING.load(std::sync::atomic::Ordering::Acquire) > 0
        {
            return;
        }
        // (v247) Le navigateur des écrans s'installait ou se mettait à jour tout seul (voir
        // `navigateur`). (v261) Sous Windows, c'est Edge (WebView2), dans ce programme :
        // rien à télécharger ; seul WebView2 peut manquer (installé par Microsoft, en
        // attendant les écrans gardent leur mire).
        if cfg!(windows) {
            if crate::navigateur::webview2_en_cours() {
                self.retry_in = 1.0;
                return;
            }
        } else {
            let dossier = minelib_assets::data_dir().join("cef");
            if crate::navigateur::lancer(dossier, crate::update::VERSION) == crate::navigateur::Etat::EnCours {
                self.retry_in = 1.0;
                return;
            }
        }
        let volume = if self.muet { 0.0 } else { self.volume };
        match Browser::start(self.cache, self.filtre, volume) {
            Err(Launch::Absent) => {
                log::info!("écrans vidéo : navigateur absent (dossier « cef »), mires affichées");
                self.absent = true;
            }
            Err(Launch::Failed) => self.failed(),
            Ok(b) => {
                // Ses pages s'ouvrent dans `apply`.
                for tab in self.tabs.values_mut() {
                    tab.opened = false;
                }
                self.browser = Some(b);
            }
        }
    }

    /// Un navigateur ne s'est pas lancé, ou s'est arrêté trop vite : nouvel essai dans
    /// `RETRY_S`, abandon après `MAX_FAILURES`.
    fn failed(&mut self) {
        self.failures += 1;
        self.retry_in = RETRY_S;
        if self.failures >= MAX_FAILURES {
            log::warn!(
                "écrans vidéo : le navigateur ne démarre pas ({} essais), mires affichées \
                 (voir logs/navigateur*.log)",
                self.failures
            );
        }
    }

    /// (v529) Pourquoi la télé `id` n'a encore aucune image de sa page, en mots, à dire sous le
    /// réticule (`Session::tele_sans_page`) ; rien tant qu'elle en a une, ou qu'elle charge depuis
    /// moins de `SANS_PAGE_S`.
    pub fn sans_page(&self, id: u32) -> Option<String> {
        let tab = self.tabs.get(&id)?;
        if tab.recues > 0 {
            return None;
        }
        let mobile = cfg!(any(target_os = "android", target_os = "ios"));
        if mobile && (self.filtre.starts_with("famille") || self.filtre.starts_with("douze")) {
            return Some(
                "sur téléphone, les pages des télés demandent « 18 ans et plus » (Paramètres \
                 avancés → Contenu du jeu)"
                    .into(),
            );
        }
        let souci = souci_du_navigateur();
        let avec = |base: &str| match &souci {
            Some(s) => format!("{base} : {s}"),
            None => base.to_string(),
        };
        if self.absent {
            return Some(avec("pas de navigateur pour les télés sur cet appareil"));
        }
        if self.failures >= MAX_FAILURES {
            return Some(avec("le navigateur des télés ne démarre pas"));
        }
        if tab.sans_image < SANS_PAGE_S {
            return None;
        }
        Some(avec(if self.browser.is_none() {
            "le navigateur des télés se lance"
        } else if !tab.opened {
            "la page n'est pas encore ouverte"
        } else {
            "la page ne donne pas encore d'image"
        }))
    }

    /// Un navigateur est lancé, ou le sera.
    fn available(&self) -> bool {
        !self.absent && self.failures < MAX_FAILURES
    }

    /// Ouvre `url` sur l'écran `id` (tout de suite, ou dès que le navigateur est lancé).
    /// `false` : pas de navigateur.
    pub fn open(&mut self, id: u32, url: &str) -> bool {
        if let Some(tab) = self.tabs.get_mut(&id) {
            if self.retenue > 0.0 && !tab.opened && tab.url == HOME_URL && url != HOME_URL {
                log::info!(
                    "écrans vidéo : écran {id}, la page ouvre directement la vidéo partagée, {:.1} s \
                     après l'arrivée (pas d'accueil avant)",
                    self.retenue_depuis
                );
            }
            tab.url = url.to_string();
            // (La nouvelle page dira elle-même si elle défile.)
            tab.scroll = 0;
            // (v391) Un nouveau lancement : de nouveau en plein écran.
            tab.plein = Plein::default();
            // Page en veille : l'adresse est ouverte à son réveil.
            if let (true, Some(b)) = (tab.opened, self.browser.as_mut()) {
                b.send(&format!("open {id} {url}"));
            }
        }
        self.available()
    }

    /// (v458) En ligne, à l'arrivée dans un monde (demande de Viendax, 6 décembre : « Foxy
    /// avait déjà lancé une vidéo YouTube quand j'ai rejoint et ça m'a chargé la page d'accueil
    /// au lieu de la vidéo où elle en était ») : pendant `s` secondes, une page neuve attend la
    /// vidéo partagée de son écran au lieu de s'ouvrir sur l'accueil de YouTube ; elle s'ouvre
    /// dessus dès qu'elle arrive ([`Displays::open`]), sur l'accueil au bout de `s` sinon.
    pub fn attends_la_video(&mut self, s: f32) {
        self.retenue = s.max(0.0);
        self.retenue_depuis = 0.0;
        if self.retenue > 0.0 {
            log::info!(
                "écrans vidéo : arrivée en ligne, les pages attendent la vidéo partagée {s:.0} s au \
                 plus avant l'accueil"
            );
        }
    }

    /// (v458) L'attente de la vidéo partagée à l'arrivée avance de `dt` : au bout, les pages
    /// qui l'attendaient encore s'ouvrent sur l'accueil (à la prochaine mise à jour).
    fn avance_attente(&mut self, dt: f32) {
        if self.retenue <= 0.0 {
            return;
        }
        self.retenue -= dt;
        self.retenue_depuis += dt;
        if self.retenue <= 0.0 {
            self.retenue = 0.0;
            let n = self
                .tabs
                .values()
                .filter(|t| t.want_awake && !t.opened && t.url == HOME_URL)
                .count();
            if n > 0 {
                log::info!(
                    "écrans vidéo : aucune vidéo partagée en {:.0} s : {n} page(s) ouverte(s) sur \
                     l'accueil",
                    self.retenue_depuis
                );
            }
        }
    }

    /// Le réticule survole le point `uv` de l'écran `id` (`None` : d'aucun écran).
    /// (v243) Où le regard coupe le plan de chaque écran, à toute distance (pour savoir si
    /// le réticule arrive sur un écran par son bord). Les écrans absents : nulle part.
    /// (v257) Avec, pour chaque écran, la distance de l'œil à son point le plus proche (voir
    /// [`screen_dist`]) : la file et sa recherche ouverte ne s'en vont qu'en s'éloignant.
    pub fn rays(&mut self, rays: &[(u32, Option<[f32; 2]>, f32)]) {
        for (id, tab) in self.tabs.iter_mut() {
            let r = rays.iter().find(|r| r.0 == *id);
            tab.ray = r.and_then(|r| r.1);
            let d = r.map_or(f32::MAX, |r| r.2);
            // Un peu de marge pour repartir : pas de va-et-vient au bord de la portée.
            let portee = crate::session::REACH + if tab.pres { 1.0 } else { 0.0 };
            tab.pres = d <= portee;
        }
    }

    pub fn hover(&mut self, aim: Option<(u32, [f32; 2])>) {
        for (id, tab) in self.tabs.iter_mut() {
            let uv = aim.filter(|a| a.0 == *id).map(|a| a.1);
            if uv != tab.cursor {
                tab.cursor = uv;
            }
            // (v257) Dans la recherche à côté (v289 : ou le volet) : la souris est à eux.
            let Some(uv) = uv else { continue };
            let (cible, q) = tab.cible(uv);
            let (bid, opened, sent) = match cible {
                Cible::Page => (*id, true, &mut tab.sent),
                Cible::Cote => match tab.cote.as_mut() {
                    Some(c) => (c.bid, c.opened, &mut c.sent),
                    None => continue,
                },
                Cible::Volet => match tab.volet.as_mut() {
                    Some(v) => (v.bid, v.opened, &mut v.sent),
                    None => continue,
                },
            };
            if opened && *sent != Some(q) {
                if let Some(b) = self.browser.as_mut() {
                    b.send(&format!("move {bid} {} {}", q.0, q.1));
                    *sent = Some(q);
                }
            }
        }
    }

    /// Appui sur l'écran `id` : clic dans sa page ; sur sa mire, pause / lecture.
    pub fn press(&mut self, id: u32, uv: [f32; 2]) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        tab.ripple = Some((uv, 0.0));
        let (cible, q) = tab.cible(uv);
        tab.appui = cible;
        // (v289) Dans le volet : le clic est à lui ; il n'a pas de champ de texte, la page et
        // la recherche perdent le leur.
        if cible == Cible::Volet {
            tab.typing_ok = 0.0;
            let blur_page = std::mem::take(&mut tab.editing);
            let blur_cote = tab.cote.as_mut().and_then(|c| {
                c.typing_ok = 0.0;
                std::mem::take(&mut c.editing).then_some(c.bid)
            });
            let Some(v) = tab.volet.as_mut() else { return };
            if let Some(b) = self.browser.as_mut() {
                if blur_page {
                    b.send(&format!("blur {id}"));
                }
                if let Some(bid) = blur_cote {
                    b.send(&format!("blur {bid}"));
                }
                if v.opened {
                    b.send(&format!("move {} {} {}", v.bid, q.0, q.1));
                    b.send(&format!("down {} {} {}", v.bid, q.0, q.1));
                    v.sent = Some(q);
                }
            }
            return;
        }
        // (v257) Dans la recherche à côté : le clic est à elle, et le clavier ne peut plus
        // aller qu'à elle (la page du lecteur perd son champ de texte, et inversement).
        if cible == Cible::Cote {
            tab.typing_ok = 0.0;
            let blur_page = std::mem::take(&mut tab.editing);
            let Some(c) = tab.cote.as_mut() else { return };
            c.typing_ok = TYPING_AFTER_CLICK;
            c.blur_in = None;
            if let Some(b) = self.browser.as_mut() {
                if blur_page {
                    b.send(&format!("blur {id}"));
                }
                if c.opened {
                    b.send(&format!("move {} {} {}", c.bid, q.0, q.1));
                    b.send(&format!("down {} {} {}", c.bid, q.0, q.1));
                    c.sent = Some(q);
                }
            }
            return;
        }
        if let Some(c) = tab.cote.as_mut() {
            c.typing_ok = 0.0;
            if std::mem::take(&mut c.editing) {
                if let Some(b) = self.browser.as_mut() {
                    b.send(&format!("blur {}", c.bid));
                }
            }
        }
        // (v243) Un clic dans la page : un champ de texte peut prendre le clavier (son focus
        // arrive du navigateur un peu après).
        tab.typing_ok = TYPING_AFTER_CLICK;
        tab.blur_in = None;
        let p = q;
        match self.browser.as_mut() {
            Some(b) => {
                b.send(&format!("move {id} {} {}", p.0, p.1));
                b.send(&format!("down {id} {} {}", p.0, p.1));
                tab.sent = Some(p);
            }
            None => tab.paused = !tab.paused,
        }
    }

    /// Fin de l'appui (`uv` : `None` si le réticule a quitté l'écran entre-temps).
    pub fn release(&mut self, id: u32, uv: Option<[f32; 2]>) {
        let Some(tab) = self.tabs.get(&id) else {
            return;
        };
        // (v257) Un appui dans la recherche à côté (v289 : ou le volet) finit chez elle.
        let ici = uv.map(|uv| tab.cible(uv)).filter(|c| c.0 == tab.appui).map(|c| c.1);
        let autre = match tab.appui {
            Cible::Page => None,
            Cible::Cote => tab.cote.as_ref().map(|c| (c.bid, c.opened, c.sent)),
            Cible::Volet => tab.volet.as_ref().map(|v| (v.bid, v.opened, v.sent)),
        };
        if tab.appui != Cible::Page {
            let Some((bid, opened, sent)) = autre else { return };
            if let (Some(q), Some(b), true) = (ici.or(sent), self.browser.as_mut(), opened) {
                b.send(&format!("up {bid} {} {}", q.0, q.1));
            }
            return;
        }
        let Some(p) = ici.or(tab.sent) else {
            return;
        };
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("up {id} {} {}", p.0, p.1));
        }
    }

    /// Molette sur l'écran `id` : fait défiler sa page (`dy` : crans × 120, positif vers
    /// le haut).
    pub fn wheel(&mut self, id: u32, uv: [f32; 2], dy: i32) {
        // (v257) Dans la recherche à côté (v289 : ou le volet) : elle défile.
        let Some(t) = self.tabs.get(&id) else { return };
        let (cible, p) = t.cible(uv);
        let bid = match cible {
            Cible::Page => Some(id),
            Cible::Cote => t.cote.as_ref().map(|c| c.bid),
            Cible::Volet => t.volet.as_ref().map(|v| v.bid),
        };
        let Some(bid) = bid else { return };
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("wheel {bid} {} {} {dy}", p.0, p.1));
        }
    }

    /// La page de l'écran `id` peut-elle défiler sous le curseur, vers le haut (`up`) ou
    /// vers le bas ? Sinon la molette reste au jeu (barre d'objets).
    pub fn page_scrolls(&self, id: u32, up: bool) -> bool {
        let bit = if up { 1 } else { 2 };
        self.browser.is_some()
            && self.tabs.get(&id).is_some_and(|t| {
                let cible = t.cursor.map_or(Cible::Page, |uv| t.cible(uv).0);
                let flags = match cible {
                    Cible::Page => t.scroll,
                    Cible::Cote => t.cote.as_ref().map_or(0, |c| c.scroll),
                    Cible::Volet => t.volet.as_ref().map_or(0, |v| v.scroll),
                };
                flags & bit != 0
            })
    }

    /// (v257) Où va le clavier de l'écran `id` : l'onglet de sa recherche à côté si un de
    /// ses champs de texte l'a, sinon sa page.
    fn clavier(&self, id: u32) -> u32 {
        self.tabs
            .get(&id)
            .and_then(|t| t.cote.as_ref())
            .filter(|c| c.opened && c.editing)
            .map_or(id, |c| c.bid)
    }

    /// Un champ de texte de la page de l'écran `id` a-t-il le focus (le clavier y va) ?
    pub fn editing(&self, id: u32) -> bool {
        self.browser.is_some()
            && self.tabs.get(&id).is_some_and(|t| {
                t.opened && t.editing || t.cote.as_ref().is_some_and(|c| c.opened && c.editing)
            })
    }

    /// Texte tapé dans le champ de texte de l'écran `id` (v254 : ou de sa recherche à côté).
    pub fn text(&mut self, id: u32, text: &str) {
        let to = self.clavier(id);
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("text {to} {text}"));
        }
    }

    /// Touche spéciale (`back`, `enter`, `ctrl+v`…) pour l'écran `id`.
    ///
    /// (v243) Entrée rend le clavier au jeu tout de suite (avant, il attendait que la page
    /// dise que son champ avait perdu le focus : les touches de déplacement tapées pendant
    /// le chargement partaient dans la barre de recherche, qui rouvrait sa liste par-dessus
    /// les résultats), et le champ perd le focus un instant après, une fois la recherche
    /// partie.
    pub fn key(&mut self, id: u32, name: &str) {
        let to = self.clavier(id);
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("key {to} {name}"));
        }
        if name == "enter" {
            if let Some(tab) = self.tabs.get_mut(&id) {
                match tab.cote.as_mut().filter(|c| c.bid == to && to != id) {
                    Some(c) => {
                        c.editing = false;
                        c.typing_ok = 0.0;
                        c.blur_in = Some(BLUR_AFTER_ENTER);
                    }
                    None => {
                        tab.editing = false;
                        tab.typing_ok = 0.0;
                        tab.blur_in = Some(BLUR_AFTER_ENTER);
                    }
                }
            }
        }
    }

    /// Le champ de texte de l'écran `id` (v254 : et de sa recherche à côté) perd le focus :
    /// le clavier revient au jeu.
    pub fn blur(&mut self, id: u32) {
        let mut cote = None;
        if let Some(tab) = self.tabs.get_mut(&id) {
            tab.editing = false;
            if let Some(c) = tab.cote.as_mut().filter(|c| c.opened) {
                c.editing = false;
                cote = Some(c.bid);
            }
        }
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("blur {id}"));
            if let Some(bid) = cote {
                b.send(&format!("blur {bid}"));
            }
        }
    }

    /// (v492) Échap dans la page de l'écran `id` (la télé en plein écran le laisse au
    /// navigateur) : la touche va à la page, et si la page est en plein écran (une vidéo de
    /// YouTube agrandie), elle en sort, comme dans un navigateur (la touche envoyée par le jeu
    /// n'y suffit pas toujours : elle arrive à la page, pas au navigateur lui-même).
    pub fn echap(&mut self, id: u32) {
        self.key(id, "escape");
        self.eval(id, PLEIN_DEFAIRE_JS);
    }

    /// Lance le script `js` dans la page de l'écran `id` (regarder ensemble : temps et
    /// pause de la vidéo).
    pub fn eval(&mut self, id: u32, js: &str) {
        if !self.tabs.get(&id).is_some_and(|t| t.opened) {
            return;
        }
        if let Some(b) = self.browser.as_mut() {
            b.send(&format!("eval {id} {js}"));
        }
    }

    /// (v353) La page de l'écran `id` montre-t-elle une vidéo (le lecteur, un Short, une
    /// vidéo de YouTube, de Dailymotion ou de Vimeo sur leur site) ?
    pub fn montre_video(&self, id: u32) -> bool {
        self.tabs
            .get(&id)
            .is_some_and(|t| t.opened && crate::watch::video_of(&t.addr).is_some())
    }

    /// (v353) Le volume de l'écran `id` monté ou baissé de `dv` (pour soi seul) : redonné
    /// tout de suite à sa page, et à chaque page qui s'y ouvrira. Rend le nouveau volume.
    /// (v444) « Le volume que j'ai changé avec les flèches sur une télé doit être conservé même
    /// si je déco-reco ; ce changement se fait par télés d'un joueur » (Viendax, 5 décembre) :
    /// toutes les télés du même propriétaire (`set_owners`) prennent ce volume, gardé pour ce
    /// joueur (`volumes_de`, écrit peu après).
    pub fn change_volume(&mut self, id: u32, dv: f32) -> f32 {
        let Some(tab) = self.tabs.get(&id) else {
            return 1.0;
        };
        // Par pas ronds (5 %), entre 0 et 100 %.
        let v = ((tab.vol + dv) * 20.0).round().clamp(0.0, 20.0) / 20.0;
        let owner = tab.owner.clone();
        let ids: Vec<u32> = if owner.is_empty() {
            vec![id]
        } else {
            if self.volumes.len() < MAX_VOLUMES || self.volumes.contains_key(&owner) {
                self.volumes.insert(owner.clone(), v);
                self.volumes_a_ecrire = Some(VOLUMES_ECRITS_APRES_S);
            }
            self.tabs.iter().filter(|(_, t)| t.owner == owner).map(|(i, _)| *i).collect()
        };
        for i in ids {
            self.donne_volume(i, v);
        }
        v
    }

    /// (v444) Le volume `v` donné à l'écran `id` et à sa page (tout de suite si elle est
    /// ouverte ; sinon à son ouverture, voir les états des pages dans `update`).
    fn donne_volume(&mut self, id: u32, v: f32) {
        let Some(tab) = self.tabs.get_mut(&id) else { return };
        tab.vol = v;
        if tab.opened {
            tab.vol_pour.clone_from(&tab.addr);
            self.eval(id, &volume_js(v));
        } else {
            tab.vol_pour.clear();
        }
    }

    /// (v444) Le propriétaire de chaque écran (`id`, son pseudo, soi pour les siens) : le
    /// volume gardé pour ses télés leur est donné (voir `change_volume`).
    pub fn set_owners(&mut self, owners: &[(u32, String)]) {
        for (id, owner) in owners {
            let owner = owner.trim().to_lowercase();
            let Some(tab) = self.tabs.get_mut(id) else { continue };
            if tab.owner == owner {
                continue;
            }
            tab.owner.clone_from(&owner);
            if let Some(v) = self.volumes.get(&owner).copied() {
                if (v - tab.vol).abs() > 1e-4 {
                    self.donne_volume(*id, v);
                }
            }
        }
    }

    /// (v444) Les volumes des télés gardés pour le joueur `moi` (`fichier_des_volumes`), lus
    /// quand il change (au début de la partie, ou un autre compte). Appelé à chaque image : rien
    /// à faire tant que c'est le même joueur.
    pub fn volumes_de(&mut self, moi: &str) {
        if self.volumes_moi.as_deref() == Some(moi) {
            return;
        }
        self.volumes_moi = Some(moi.to_string());
        let fichier = fichier_des_volumes(moi);
        if self.volumes_fichier.as_ref() != Some(&fichier) {
            self.charge_volumes(fichier);
        }
    }

    /// (v444) Lit les volumes de `fichier` (rien : aucun de gardé), après avoir écrit ceux du
    /// fichier d'avant s'il en restait à écrire, et les donne aux écrans dont on connaît le
    /// propriétaire.
    fn charge_volumes(&mut self, fichier: std::path::PathBuf) {
        self.ecrit_volumes();
        self.volumes = std::fs::read_to_string(&fichier).map(|t| lire_volumes(&t)).unwrap_or_default();
        if !self.volumes.is_empty() {
            log::info!(
                "écrans vidéo : volume des télés de {} joueur(s) repris ({})",
                self.volumes.len(),
                fichier.display()
            );
        }
        self.volumes_fichier = Some(fichier);
        let a_donner: Vec<(u32, f32)> = self
            .tabs
            .iter()
            .filter_map(|(id, t)| self.volumes.get(&t.owner).map(|v| (*id, *v)))
            .filter(|(id, v)| self.tabs.get(id).is_some_and(|t| (t.vol - v).abs() > 1e-4))
            .collect();
        for (id, v) in a_donner {
            self.donne_volume(id, v);
        }
    }

    /// (v444) Les volumes des télés changés sont gardés peu après (`VOLUMES_ECRITS_APRES_S`).
    fn avance_volumes(&mut self, dt: f32) {
        if let Some(t) = self.volumes_a_ecrire.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                self.ecrit_volumes();
            }
        }
    }

    /// (v444) Écrit les volumes s'il en reste à écrire (un fichier à côté, puis renommé).
    fn ecrit_volumes(&mut self) {
        if self.volumes_a_ecrire.take().is_none() {
            return;
        }
        let Some(fichier) = self.volumes_fichier.clone() else { return };
        if let Some(dir) = fichier.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = fichier.with_extension("teles.tmp");
        let r = std::fs::write(&tmp, ecrire_volumes(&self.volumes)).and_then(|()| std::fs::rename(&tmp, &fichier));
        if let Err(e) = r {
            log::warn!("écrans vidéo : volumes des télés non gardés ({}) : {e}", fichier.display());
        }
    }

    /// (v388) Le son de l'écran `id` selon la distance de celui qui écoute (0 à 1 :
    /// `pa::tv_gain`), redonné à sa page dans `update` quand il change d'un pas.
    pub fn set_reach(&mut self, id: u32, reach: f32) {
        if let Some(t) = self.tabs.get_mut(&id) {
            t.reach = reach.clamp(0.0, 1.0);
        }
    }

    /// Met en pause les vidéos et les sons en cours sur tous les écrans (sans rien
    /// relancer ensuite).
    pub fn pause_all(&mut self) {
        let ids: Vec<u32> = self
            .tabs
            .iter()
            .filter(|(_, t)| t.opened)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.eval(id, PAUSE_JS);
        }
    }

    /// États rapportés par les pages depuis le dernier appel (adresse, temps de la vidéo,
    /// pause, pub ; `{"u":…,"t":…,"p":…,"a":…,"i":…}`), dans l'ordre.
    pub fn take_states(&mut self) -> Vec<(u32, String)> {
        std::mem::take(&mut self.states)
    }

    /// (v377) Le son des vidéos des écrans depuis le dernier appel, dans l'ordre : (écran,
    /// graves, médiums, aigus de 0 à 255), environ 25 fois par seconde pour chaque écran
    /// écouté (`listen`) dont la vidéo joue.
    pub fn take_sounds(&mut self) -> Vec<(u32, [u8; 3])> {
        std::mem::take(&mut self.sounds)
    }

    /// (v377) Demande à la page de l'écran `id` d'écouter sa vidéo (à redire chaque seconde :
    /// la page s'arrête d'elle-même 2,5 s après la dernière demande).
    pub fn listen(&mut self, id: u32) {
        self.eval(id, LISTEN_JS);
    }

    /// (v377) La vidéo de l'écran `id` joue-t-elle, hors publicité ? (« Pas pendant les
    /// pubs » : les machines de soirée ne suivent alors pas son son.)
    pub fn show_on(&self, id: u32) -> bool {
        self.tabs.get(&id).is_some_and(|t| t.opened && t.playing && !t.ad)
    }

    /// Image actuelle de l'écran `id` : version, largeur, hauteur, pixels BGRA (v439 : partagés,
    /// le rendu les envoie à la carte sans les recopier ici).
    pub fn frame(&self, id: u32) -> Option<(u64, u32, u32, &Arc<Vec<u8>>)> {
        let t = self.tabs.get(&id)?;
        Some((t.version, t.size.0, t.size.1, &t.pixels))
    }

    /// (v398) La dernière image de la page d'un écran et où y est la vidéo (l'état de la
    /// page : `vr`), pour les couleurs des machines de soirée : l'image de la page seule (pas
    /// celle de l'écran, où peuvent sortir le volet et la recherche à côté, ni assombrie en
    /// veille). `None` : pas encore d'image.
    pub fn video_frame(&self, id: u32) -> Option<VideoFrame<'_>> {
        let t = self.tabs.get(&id)?;
        (!t.page.is_empty()).then_some(VideoFrame {
            version: t.page_version,
            size: t.page_size,
            pixels: &t.page,
            video: t.video,
        })
    }

    /// (v398) Les écrans que suivent des machines de soirée : au moins `FPS_FOLLOWED` images
    /// par seconde même hors de la vue du joueur (2 avant : leurs couleurs ne suivaient plus
    /// la vidéo quand on regardait les machines).
    pub fn follow(&mut self, ids: Vec<u32>) {
        self.followed = ids;
    }

    /// Avance d'une image : reçoit pages et évènements du navigateur, redessine ; arrête
    /// le navigateur après `IDLE_STOP_S` sans écran, le relance s'il s'est arrêté.
    pub fn update(&mut self, dt: f32) {
        self.retry_in = (self.retry_in - dt).max(0.0);
        self.avance_volumes(dt);
        self.avance_attente(dt);
        // (v398) L'essai réel du plein écran, à la demande.
        self.essai_dans -= dt;
        if self.essai_dans <= 0.0 {
            self.essai_dans = 2.0;
            essai_demande();
        }
        // (v243) Fenêtre de saisie après un clic, et champ qui perd le focus après Entrée ;
        // temps depuis lequel un onglet voudrait moins d'images par seconde.
        let mut blur = Vec::new();
        let mut recapturer = Vec::new();
        let mut cliches = Vec::new();
        let mut defaire = Vec::new();
        for (id, tab) in self.tabs.iter_mut() {
            tab.lower_for = if tab.want_fps < tab.fps_sent {
                tab.lower_for + dt
            } else {
                0.0
            };
            tab.typing_ok = (tab.typing_ok - dt).max(0.0);
            tab.plein.passe(dt);
            // (v401) Une page coincée en plein écran (YouTube pas) : elle en sort.
            if tab.opened && tab.plein.a_defaire() {
                defaire.push(*id);
            }
            // (v400) Une vidéo qui joue sans image du navigateur depuis `RECAPTURE_S` : la
            // capture de son onglet est recréée (au plus toutes les `RECAPTURE_ENCORE_S`).
            tab.sans_image += dt;
            tab.recapture_dans = (tab.recapture_dans - dt).max(0.0);
            if tab.opened
                && tab.playing
                && !tab.ad
                && tab.sans_image > RECAPTURE_S
                && tab.recapture_dans <= 0.0
            {
                tab.recapture_dans = RECAPTURE_ENCORE_S;
                recapturer.push((*id, tab.sans_image));
            }
            // (v400) Ce que l'écran montre 2 et 6 s après son passage en plein écran.
            if let Some((t, r0, k)) = tab.cliches.as_mut() {
                *t += dt;
                if *t >= if *k == 0 { 2.0 } else { 6.0 } {
                    cliches.push(Cliche {
                        id: *id,
                        depuis: *t,
                        images: tab.recues.wrapping_sub(*r0),
                        n: *k,
                        pixels: tab.pixels.clone(),
                        taille: tab.size,
                        largeur: tab.largeur,
                        volet: tab.o,
                        recherche: tab.s,
                        page_fs: tab.page_fs,
                    });
                    *k += 1;
                }
                if *k >= 2 {
                    tab.cliches = None;
                }
            }
            if let Some(t) = tab.blur_in.as_mut() {
                *t -= dt;
                if *t <= 0.0 {
                    tab.blur_in = None;
                    blur.push(*id);
                }
            }
        }
        if let Some(b) = self.browser.as_mut() {
            for id in defaire {
                log::warn!(
                    "écrans vidéo : écran {id}, page en plein écran sans le lecteur de YouTube \
                     (affichage normal, défilement et plein écran bloqués) : elle en sort"
                );
                b.send(&format!("eval {id} {PLEIN_DEFAIRE_JS}"));
            }
            for (id, sans) in recapturer {
                log::warn!(
                    "écrans vidéo : écran {id}, sa vidéo joue mais aucune image n'en vient depuis \
                     {sans:.1} s : capture recréée"
                );
                b.send(&format!("recapture {id}"));
            }
        }
        for c in cliches {
            c.enregistrer();
        }
        // (v389) La distance de chaque page (`reach_js`), redonnée quand elle a changé d'un
        // pas (`REACH_STEP`), au plus toutes les `REACH_EVERY` secondes, et redite toutes les
        // `REACH_AGAIN` secondes tant qu'elle baisse le son (une page rechargée l'a perdue).
        let mut gains = Vec::new();
        for (id, tab) in self.tabs.iter_mut() {
            tab.reach_wait = (tab.reach_wait - dt).max(0.0);
            tab.reach_again = (tab.reach_again - dt).max(0.0);
            let due = reach_changed(tab.reach_sent, tab.reach)
                || (tab.reach < 1.0 && tab.reach_again <= 0.0);
            if tab.opened && tab.reach_wait <= 0.0 && due {
                tab.reach_sent = tab.reach;
                tab.reach_wait = REACH_EVERY;
                tab.reach_again = REACH_AGAIN;
                gains.push((*id, tab.reach));
            }
        }
        for (id, g) in gains {
            self.eval(id, &reach_js(g));
        }
        // (v257) La recherche à côté : saisie, perte du focus après Entrée, et fermeture
        // (son onglet se ferme une fois qu'elle est rentrée sous la file).
        let mut fermees = Vec::new();
        for tab in self.tabs.values_mut() {
            let Some(c) = tab.cote.as_mut() else { continue };
            c.typing_ok = (c.typing_ok - dt).max(0.0);
            if let Some(t) = c.blur_in.as_mut() {
                *t -= dt;
                if *t <= 0.0 {
                    c.blur_in = None;
                    blur.push(c.bid);
                }
            }
            c.fermee = if c.voulue { 0.0 } else { c.fermee + dt };
            if !c.voulue && c.fermee >= COTE_FERME_S {
                if c.opened {
                    fermees.push(c.bid);
                }
                tab.cote = None;
                tab.dirty = true;
            }
        }
        for id in blur {
            if let Some(b) = self.browser.as_mut() {
                b.send(&format!("blur {id}"));
            }
        }
        for bid in fermees {
            if let Some(b) = self.browser.as_mut() {
                b.send(&format!("close {bid}"));
            }
        }
        // (v253) La file d'attente du lecteur s'ouvre ou se ferme (la page la fait glisser) ;
        // redit au plus une fois par seconde à une page qui ne l'a pas encore fait. (v257) Et
        // la recherche à côté.
        let mut panneaux = Vec::new();
        for (id, tab) in self.tabs.iter_mut() {
            let sur_lecteur = crate::watch::is_player(&tab.addr);
            let voulu = (
                tab.panel_open,
                tab.cote.as_ref().filter(|c| c.voulue).map_or("", |c| c.site),
            );
            if !tab.opened || !sur_lecteur || tab.panel_page == Some(voulu) {
                continue;
            }
            if tab.panel_sent != Some(voulu) || tab.panel_ago >= 1.0 {
                tab.panel_sent = Some(voulu);
                tab.panel_ago = 0.0;
                panneaux.push((*id, voulu));
            }
        }
        for (id, (o, r)) in panneaux {
            self.eval(
                id,
                &format!(
                    "(()=>{{if(window.__mlb&&window.__mlb.panneau)window.__mlb.panneau({o},'{r}');}})()"
                ),
            );
        }
        // (v289) Le volet d'un écran est créé la première fois qu'on le fait venir ; tant
        // qu'il est sorti, il reçoit son état (file, historique, recherche ouverte, en ligne)
        // dès qu'il change, et chaque seconde (sa page a pu se recharger).
        let nouveaux: Vec<u32> = self
            .tabs
            .iter()
            .filter(|(_, t)| t.panel_open && t.volet.is_none())
            .map(|(id, _)| *id)
            .collect();
        for id in nouveaux {
            let bid = self.bid_libre(id, VOLET_BID);
            if let Some(t) = self.tabs.get_mut(&id) {
                t.volet = Some(Volet::new(bid));
                log::info!("écrans vidéo : écran {id}, volet ouvert (onglet {bid})");
            }
        }
        let mut etats = Vec::new();
        for tab in self.tabs.values_mut() {
            let etat = etat_volet(tab);
            let sorti = tab.o > 0.0;
            let Some(v) = tab.volet.as_mut().filter(|v| v.opened) else { continue };
            v.etat_ago += dt;
            if !sorti {
                v.etat = None;
                continue;
            }
            if v.etat.as_deref() != Some(etat.as_str()) || v.etat_ago >= 1.0 {
                v.etat_ago = 0.0;
                etats.push((v.bid, etat.clone()));
                v.etat = Some(etat);
            }
        }
        if let Some(b) = self.browser.as_mut() {
            for (bid, etat) in etats {
                b.send(&format!(
                    "eval {bid} (()=>{{if(window.__mlb&&window.__mlb.etat)window.__mlb.etat({etat});}})()"
                ));
            }
        }
        if self.tabs.is_empty() {
            self.idle += dt;
            if self.idle >= IDLE_STOP_S && self.browser.is_some() {
                log::info!("écrans vidéo : plus d'écran, navigateur arrêté");
                self.browser = None;
            }
        }
        // (v439) Les images de page remplacées à cette image (voir `recycle`).
        let mut olds: Vec<Arc<Vec<u8>>> = Vec::new();
        if let Some(b) = self.browser.as_mut() {
            if let Some((code, ran)) = b.ended() {
                self.browser = None;
                for tab in self.tabs.values_mut() {
                    tab.page = Arc::default();
                    tab.editing = false;
                    tab.scroll = 0;
                    tab.opened = false;
                    tab.dirty = true;
                    if let Some(c) = tab.cote.as_mut() {
                        c.page.clear();
                        c.editing = false;
                        c.scroll = 0;
                        c.opened = false;
                    }
                    if let Some(v) = tab.volet.as_mut() {
                        v.page.clear();
                        v.scroll = 0;
                        v.opened = false;
                    }
                }
                if code == Some(crate::edge::SANS_WEBVIEW2) {
                    // (v261) Edge WebView2 manque sur ce PC : son installateur officiel, et
                    // un nouvel essai une fois installé.
                    log::warn!("écrans vidéo : Edge WebView2 n'est pas installé");
                    if crate::navigateur::installer_webview2() {
                        self.retry_in = 2.0;
                    } else {
                        self.failed();
                    }
                } else if code == Some(2) && ran < 10.0 && self.cache + 1 < MAX_CACHES {
                    // Sa session est tenue par un autre navigateur (un autre jeu ouvert) :
                    // on en prend une autre, tout de suite.
                    self.cache += 1;
                    log::warn!(
                        "écrans vidéo : session du navigateur déjà prise (un autre jeu \
                         ouvert ?), essai avec cef-cache-{}",
                        self.cache + 1
                    );
                } else {
                    log::warn!(
                        "écrans vidéo : le navigateur s'est arrêté après {ran:.1} s \
                         (code {code:?}), relancé (voir logs/navigateur*.log)"
                    );
                    self.failed();
                }
            } else {
                let (frames, events) = b.take();
                // Une page est arrivée : ce navigateur marche, les ratés sont oubliés. (v529)
                // Plus de souci à dire sous le réticule.
                if !frames.is_empty() {
                    self.failures = 0;
                    souci_navigateur_fini();
                }
                for (id, (w, h, px)) in frames {
                    if let Some(tab) = self.tabs.get_mut(&id) {
                        tab.recues = tab.recues.wrapping_add(1);
                        tab.sans_image = 0.0;
                        // (v439) L'ancienne, rendue au fil du navigateur une fois l'écran
                        // redessiné (voir plus bas, `recycle`).
                        olds.push(std::mem::replace(&mut tab.page, Arc::new(px)));
                        tab.page_size = (w, h);
                        tab.page_version += 1;
                        tab.dirty = true;
                    } else if let Some(tab) = self
                        .tabs
                        .values_mut()
                        .find(|t| t.cote.as_ref().is_some_and(|c| c.bid == id))
                    {
                        // (v257) La recherche à côté : recollée dans l'image de l'écran.
                        if let Some(c) = tab.cote.as_mut() {
                            c.page = px;
                            c.page_size = (w, h);
                        }
                        tab.dirty |= tab.o > 0.0 && tab.s > 0.0;
                    } else if let Some(tab) = self
                        .tabs
                        .values_mut()
                        .find(|t| t.volet.as_ref().is_some_and(|v| v.bid == id))
                    {
                        // (v289) Le volet : recollé dans l'image de l'écran s'il est sorti.
                        if let Some(v) = tab.volet.as_mut() {
                            v.page = px;
                            v.page_size = (w, h);
                        }
                        tab.dirty |= tab.o > 0.0;
                    }
                }
                let mut recherches = Vec::new();
                let mut navs = Vec::new();
                for (id, ev) in events {
                    // (v289) Un évènement du volet d'un écran : ses ordres (Google, retour,
                    // suivant, recherche, vidéo retirée de la file) et son défilement.
                    if let Some((sid, tab)) = self
                        .tabs
                        .iter_mut()
                        .find(|(_, t)| t.volet.as_ref().is_some_and(|v| v.bid == id))
                    {
                        match ev {
                            Event::Scroll(f) => {
                                if let Some(v) = tab.volet.as_mut() {
                                    v.scroll = f;
                                }
                            }
                            Event::Blocked(raison) => self.blocked.push((*sid, raison)),
                            Event::Ordre(o) => match (ordre_recherche(&o), ordre_nav(&o)) {
                                (Some(site), _) => recherches.push((*sid, site)),
                                (None, Some(nav)) => navs.push((*sid, nav)),
                                // (v492) Le tchat, la sortie du plein écran : au jeu.
                                (None, None) => match ordre_jeu(&o) {
                                    Some(j) => self.jeu.push((*sid, j)),
                                    None => self.orders.push((*sid, o, false)),
                                },
                            },
                            Event::Editing(_)
                            | Event::State(_)
                            | Event::History(_)
                            | Event::Sound(_) => {}
                        }
                        continue;
                    }
                    let Some(tab) = self.tabs.get_mut(&id) else {
                        // (v257) Un évènement de la recherche à côté d'un écran.
                        let Some((sid, tab)) = self
                            .tabs
                            .iter_mut()
                            .find(|(_, t)| t.cote.as_ref().is_some_and(|c| c.bid == id))
                        else {
                            continue;
                        };
                        let Some(c) = tab.cote.as_mut() else { continue };
                        match ev {
                            Event::Editing(on) => c.editing = on && c.typing_ok > 0.0,
                            Event::State(st) => {
                                let u = page_address(&st).unwrap_or_default();
                                if crate::watch::is_player(&u) {
                                    // Une vidéo ouverte là malgré tout (le lecteur) : dans la
                                    // file, et la recherche revient où elle en était.
                                    if let Some(v) = crate::watch::video_of(&u) {
                                        self.orders.push((*sid, format!(r#"{{"clic":"{v}"}}"#), true));
                                    }
                                    b.send(&format!("open {id} {}", c.url));
                                } else if !u.is_empty() {
                                    c.url = u;
                                }
                            }
                            Event::Scroll(f) => c.scroll = f,
                            Event::History(_) | Event::Sound(_) => {}
                            Event::Blocked(raison) => self.blocked.push((*sid, raison)),
                            Event::Ordre(o) => self.orders.push((*sid, o, true)),
                        }
                        continue;
                    };
                    match ev {
                        // (v243) Un champ ne prend le clavier que juste après un clic.
                        Event::Editing(on) => tab.editing = on && tab.typing_ok > 0.0,
                        Event::State(s) => {
                            if let Some(u) = page_address(&s) {
                                tab.addr = u;
                            }
                            tab.playing = page_playing(&s);
                            tab.ad = page_ad(&s);
                            tab.video = page_video(&s);
                            tab.panel_page = page_panel(&s);
                            // (v353) Une page qui s'ouvre (vidéo suivante, autre site) : le
                            // volume de l'écran lui est redonné, s'il n'est pas à fond.
                            if tab.vol < 0.999 && tab.vol_pour != tab.addr {
                                tab.vol_pour.clone_from(&tab.addr);
                                b.send(&format!("eval {id} {}", volume_js(tab.vol)));
                            }
                            // (v389) Une autre page (ou rechargée) : la distance lui est
                            // redonnée (`update`).
                            if tab.reach_pour != tab.addr {
                                tab.reach_pour.clone_from(&tab.addr);
                                tab.reach_sent = 1.0;
                            }
                            // (v354) Une vidéo de YouTube sur son site qui joue : « F » à la
                            // place du joueur, pour la mettre en plein écran dans l'écran (pas
                            // si elle l'est déjà). (v391) Jusqu'à ce que la page le soit
                            // (`Plein`, `PLEIN_ESSAIS`), puis plus rien pour ce lancement.
                            // (v397) Un double clic sur le lecteur au lieu de F.
                            // (v401) En plein écran : la page et (YouTube) son lecteur.
                            let (fs, fy) = (page_plein_ecran(&s), page_plein_youtube(&s));
                            tab.page_fs = fs && fy;
                            if let Some(v) = video_youtube_du_site(&tab.addr) {
                                match tab.plein.etat(&v, tab.playing, tab.ad, fs, fy) {
                                    PleinAct::Appui(n) => {
                                        log::info!(
                                            "écrans vidéo : écran {id}, {v} mise en plein écran \
                                             (double clic sur le lecteur, essai {n} sur {PLEIN_ESSAIS})"
                                        );
                                        b.send(&format!("double {id}"));
                                        b.send(&format!("eval {id} {PLEIN_SECOURS_JS}"));
                                    }
                                    PleinAct::Fait(n) if n > 0 => {
                                        log::info!("écrans vidéo : écran {id}, {v} en plein écran (essai {n})");
                                        // (v400) Ce que l'écran en montre, au journal.
                                        tab.cliches = Some((0.0, tab.recues, 0));
                                    }
                                    PleinAct::Abandon => log::warn!(
                                        "écrans vidéo : écran {id}, {v} toujours pas en plein écran après \
                                         {PLEIN_ESSAIS} essais (double clic, puis le bouton du lecteur) : \
                                         voir navigateur-sortie.log"
                                    ),
                                    PleinAct::Fait(_) | PleinAct::Rien => {}
                                }
                            }
                            // (v397) Pendant le double clic (pause puis reprise), regarder
                            // ensemble ne voit pas la page.
                            if tab.plein.muet <= 0.0 {
                                self.states.push((id, s))
                            }
                        }
                        Event::Scroll(f) => tab.scroll = f,
                        Event::History(h) => tab.history = h,
                        // (v377) Le son de sa vidéo (machines de soirée).
                        Event::Sound(bands) => self.sounds.push((id, bands)),
                        Event::Blocked(raison) => self.blocked.push((id, raison)),
                        // (v257) Le bouton de la file : la recherche à côté, ici même.
                        Event::Ordre(o) => match ordre_recherche(&o) {
                            Some(site) => recherches.push((id, site)),
                            None => self.orders.push((id, o, false)),
                        },
                    }
                }
                for (id, site) in recherches {
                    self.recherche(id, site);
                }
                for (id, nav) in navs {
                    match nav {
                        Nav::Google => {
                            self.open(id, RECHERCHE);
                        }
                        Nav::Twitch => {
                            self.open(id, TWITCH);
                        }
                        Nav::Retour => self.history(id, false),
                        Nav::Suivant => self.history(id, true),
                    }
                }
            }
        }
        if !self.tabs.is_empty() {
            self.launch();
        }
        self.apply();
        let loading = self.available();
        for tab in self.tabs.values_mut() {
            if tab.loading != loading {
                tab.loading = loading;
                tab.dirty = true;
            }
            tab.update(dt);
        }
        // (v439) Les écrans redessinés ne montrent plus les anciennes images de leur page : celles
        // que rien d'autre ne tient (ni le rendu qui les envoie, ni un cliché) repartent au fil
        // du navigateur, qui y lit les suivantes. Ni libérées ici (3,6 Mo chacune, sur le fil des
        // images), ni demandées de nouveau au système par lui.
        if let Some(b) = self.browser.as_ref() {
            b.recycle(olds.into_iter().filter_map(|o| Arc::try_unwrap(o).ok()));
        }
    }
}

/// L'adresse où mène le bouton Google du volet (SafeSearch est imposé par le navigateur).
/// (v289) Les boutons qui étaient en haut à gauche de l'écran (loupe, vidéo, retour,
/// suivant) sont partis, demande du propriétaire : Google, retour et suivant sont en haut
/// du volet de gauche, et la recherche de YouTube y a son bouton parmi les sites.
pub const RECHERCHE: &str = "https://www.google.com/";
/// (v211) La recherche de YouTube.
pub const RECHERCHE_VIDEO: &str = "https://www.youtube.com/";
/// (v291) L'adresse où mène le bouton Twitch du volet (demande du propriétaire).
pub const TWITCH: &str = "https://www.twitch.tv/";

/// (v253) La file d'attente du lecteur YouTube, sur la droite de l'écran (largeur
/// `PANNEAU_U`..1, 352 px de 1280 dans la page). Comme les boutons, et pour soi seul : elle
/// ne vient que si le regard **entre sur l'écran par son bord droit** et reste sur elle ; elle
/// s'en va dès qu'on regarde ailleurs sur l'écran (et il faut revenir par le bord), ou qu'on
/// s'éloigne (hors de portée de main ; elle revient en se rapprochant sans quitter la
/// zone). La page la fait glisser depuis la droite, et la vidéo se réduit à côté (jamais
/// par-dessus).
///
/// (v289) Le volet est maintenant **à gauche**, sur **toutes les pages** (demande du
/// propriétaire) : il vient en entrant sur l'écran par son bord gauche, sur sa zone
/// (`0..PANNEAU_U`), et repart vers la gauche ; mêmes règles qu'avant, en miroir. C'est une
/// page à part (`panneau.html`, son propre onglet du navigateur, voir [`Volet`]) que le jeu
/// colle sur la gauche de la page de l'écran ; sur le lecteur, la vidéo se décale vers la
/// droite d'autant (jamais par-dessus) ; (v294) ailleurs, la page se met en page plus étroite
/// et le jeu la décale à droite du volet (voir `Tab::range`).
const PANNEAU_U: f32 = VOLET_W as f32 / PAGE_W as f32;
/// (v253) Un peu de marge avant de la refermer en allant vers la vidéo.
const PANNEAU_MARGE: f32 = 0.02;
/// (v361) Parti plus longtemps que ça (secondes, hors de portée), le volet laissé ouvert
/// est oublié : revenir devant l'écran ne le rouvre plus, il faut refaire le geste du bord
/// (demande du propriétaire : « au bout de 3,5 secondes, ça ne doit plus l'ouvrir »).
const PANNEAU_OUBLI_S: f32 = 3.5;

/// (v257) La recherche à côté du lecteur : largeur de son onglet (pixels de page ; la
/// largeur du trou de `lecteur.html`), et temps qu'il reste ouvert après « Fermer la
/// recherche », le temps qu'elle rentre sous la file.
const COTE_W: u32 = 464;
const COTE_FERME_S: f32 = 0.5;
/// (v257) Numéro de l'onglet de recherche d'un écran : celui de l'écran mêlé à ceci.
const COTE_BID: u32 = 0x5EA2_C4E5;
/// (v289) Le volet : largeur de son onglet (pixels de page), numéro de son onglet (celui de
/// l'écran mêlé à ceci), et temps pour glisser (comme la vidéo du lecteur, `lecteur.html`).
const VOLET_W: u32 = 352;
const VOLET_BID: u32 = 0x7C1E_A5E7;
const GLISSE_S: f32 = 0.28;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Panneau {
    /// Entré par le bord gauche (v289 ; le droit avant), sur la zone du volet, et pas
    /// reparti ailleurs depuis.
    armed: bool,
    /// Où le regard coupait le plan de l'écran à l'image d'avant.
    prev: Option<[f32; 2]>,
    /// (v361) Depuis quand le joueur est hors de portée de l'écran (secondes).
    absent: f32,
}

impl Panneau {
    /// La file doit-elle être ouverte ? (v257) `etendu` : la recherche est ouverte à côté
    /// (demande du joueur) : l'écran entier est à elle, et ni regarder la vidéo ni regarder
    /// ailleurs ne referme rien ; seul s'éloigner (`pres` faux : hors de portée de main) fait
    /// tout glisser vers la gauche, et se rapprocher le rouvre tel quel. Fermer la recherche
    /// remet les règles de la file seule (glisser sur la vidéo la referme).
    ///
    /// (v361) Parti plus de `PANNEAU_OUBLI_S` : il ne se rouvre plus tout seul en revenant.
    fn target(
        &mut self,
        cursor: Option<[f32; 2]>,
        ray: Option<[f32; 2]>,
        etendu: bool,
        pres: bool,
        dt: f32,
    ) -> bool {
        self.absent = if pres { 0.0 } else { self.absent + dt };
        if self.absent > PANNEAU_OUBLI_S {
            self.armed = false;
        }
        let prev = std::mem::replace(&mut self.prev, ray);
        if etendu && self.armed {
            return pres;
        }
        let Some(p) = ray.filter(|p| on_screen(*p)) else {
            self.armed = false;
            return false;
        };
        if !prev.is_some_and(on_screen) {
            self.armed = prev.is_some_and(|q| q[0] < 0.0) && p[0] <= PANNEAU_U;
        }
        if !self.armed || cursor.is_none() {
            return false;
        }
        if p[0] > PANNEAU_U + PANNEAU_MARGE {
            self.armed = false;
            return false;
        }
        true
    }
}

/// (v257) La recherche de YouTube à côté du lecteur d'un écran (demande du joueur) : un
/// deuxième onglet du navigateur, à elle (`COTE_W` × `PAGE_H`). (v289) Le jeu la colle à
/// droite du volet, d'où elle sort en glissant (voir `Tab::coller`). Pour soi seul : rien
/// n'en part aux autres joueurs, sauf les vidéos qu'on y clique (dans la file).
struct Cote {
    /// Numéro de son onglet dans le navigateur.
    bid: u32,
    /// (v265) Le site où l'on cherche (`yt`, `dm`, `vm`), et une page à ouvrir dans son onglet
    /// (on vient d'en changer).
    site: &'static str,
    change: Option<String>,
    /// Voulue ouverte (« Fermer la recherche » la met à faux), et depuis quand elle ne
    /// l'est plus.
    voulue: bool,
    fermee: f32,
    /// Adresse où elle en est (rouverte là), telle que la page la dit.
    url: String,
    /// Dernière image de son onglet (BGRA) et sa taille ; vide tant qu'il n'y en a pas.
    page: Vec<u8>,
    page_size: (u32, u32),
    /// Onglet ouvert dans le navigateur, et images par seconde demandées.
    opened: bool,
    fps_sent: i32,
    /// Dernier point envoyé au navigateur.
    sent: Option<(i32, i32)>,
    /// Comme pour la page de l'écran : champ de texte actif, saisie permise après un clic,
    /// perte du focus après Entrée, défilement sous la souris.
    editing: bool,
    typing_ok: f32,
    blur_in: Option<f32>,
    scroll: u8,
}

impl Cote {
    fn new(bid: u32, site: &'static str, url: &str) -> Self {
        Self {
            bid,
            site,
            change: None,
            voulue: true,
            fermee: 0.0,
            url: url.to_string(),
            page: Vec::new(),
            page_size: (0, 0),
            opened: false,
            fps_sent: 0,
            sent: None,
            editing: false,
            typing_ok: 0.0,
            blur_in: None,
            scroll: 0,
        }
    }
}

/// (v289) Le volet d'un écran : la page `panneau.html` dans son propre onglet du navigateur
/// (`VOLET_W` × `PAGE_H`), ouvert la première fois qu'on le fait venir et gardé tant que
/// la page de l'écran l'est. Le jeu lui dit la file, l'historique et la recherche ouverte
/// (`__mlb.etat`), elle répond par des ordres (voir `Displays::ordre_volet`).
struct Volet {
    /// Numéro de son onglet dans le navigateur.
    bid: u32,
    /// Dernière image de son onglet (BGRA) et sa taille ; vide tant qu'il n'y en a pas.
    page: Vec<u8>,
    page_size: (u32, u32),
    /// Onglet ouvert dans le navigateur, et images par seconde demandées.
    opened: bool,
    fps_sent: i32,
    /// Dernier point envoyé au navigateur.
    sent: Option<(i32, i32)>,
    /// Sa liste peut défiler sous la souris : vers le haut (1), vers le bas (2).
    scroll: u8,
    /// Dernier état donné à la page, et depuis quand (redit chaque seconde tant qu'il est
    /// visible : la page peut avoir été rechargée).
    etat: Option<String>,
    etat_ago: f32,
}

impl Volet {
    fn new(bid: u32) -> Self {
        Self {
            bid,
            page: Vec::new(),
            page_size: (0, 0),
            opened: false,
            fps_sent: 0,
            sent: None,
            scroll: 0,
            etat: None,
            etat_ago: 0.0,
        }
    }
}

/// (v289) Ce que vise un point de l'écran : la page, la recherche à côté ou le volet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Cible {
    #[default]
    Page,
    Cote,
    Volet,
}

/// (v289) Le fond sombre sous le volet, la recherche ou un Short décalé (BGRA).
const SOMBRE: [u8; 4] = [15, 15, 15, 255];

/// (v289) Un glissement de 0 à 1 en douceur (accélère puis ralentit).
fn doux(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// (v289) Colle l'image `src` (`sw` × `sh`, celle d'un onglet de `PAGE_H` pixels de page de
/// haut) dans `dst` (`w` × `h`, l'image de la page de l'écran, `PAGE_W` pixels de page de
/// large) : le bord gauche de `src` à `gauche`, en pixels de page (négatif : sa gauche est
/// hors de l'écran), et seulement dans les colonnes `[x0, x1)` (pixels de page). Ce qui
/// dépasse de `src` (ou tout, sans image) est sombre.
#[allow(clippy::too_many_arguments)]
fn colle(dst: &mut [u8], w: usize, h: usize, gauche: f32, x0: f32, x1: f32, src: &[u8], sw: usize, sh: usize) {
    if w == 0 || h == 0 || dst.len() < w * h * 4 {
        return;
    }
    let k = w as f32 / PAGE_W as f32;
    let a = ((x0.max(0.0) * k).round() as usize).min(w);
    let b = ((x1.min(PAGE_W as f32) * k).round() as usize).min(w);
    if a >= b {
        return;
    }
    let vide = sw == 0 || sh == 0 || src.len() < sw * sh * 4;
    // Pixels de `src` par pixel de page.
    let sk = if vide { 1.0 } else { sh as f32 / PAGE_H as f32 };
    let colonnes: Vec<Option<usize>> = (a..b)
        .map(|x| {
            let px = (x as f32 + 0.5) / k - gauche;
            let sx = (px * sk).floor();
            (!vide && sx >= 0.0 && (sx as usize) < sw).then_some(sx as usize)
        })
        .collect();
    // Une suite de colonnes qui se suivent (même échelle) : copiée d'un bloc.
    let suite = colonnes.iter().flatten().count() == colonnes.len()
        && colonnes.windows(2).all(|c| c[1] == c[0].map(|x| x + 1));
    for y in 0..h {
        let ligne = &mut dst[(y * w + a) * 4..(y * w + b) * 4];
        if vide {
            for p in ligne.chunks_exact_mut(4) {
                p.copy_from_slice(&SOMBRE);
            }
            continue;
        }
        let sy = (y * sh / h).min(sh - 1);
        if suite {
            let s0 = colonnes[0].unwrap_or(0);
            let n = colonnes.len();
            ligne.copy_from_slice(&src[(sy * sw + s0) * 4..(sy * sw + s0 + n) * 4]);
            continue;
        }
        for (p, c) in ligne.chunks_exact_mut(4).zip(&colonnes) {
            match c {
                Some(sx) => {
                    let i = (sy * sw + sx) * 4;
                    p.copy_from_slice(&src[i..i + 4]);
                }
                None => p.copy_from_slice(&SOMBRE),
            }
        }
    }
}

/// Le point est-il sur l'écran ?
fn on_screen(p: [f32; 2]) -> bool {
    (0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1])
}

/// (v389) La distance d'un écran est redonnée à sa page au plus toutes les tant de secondes,
/// et seulement si elle a changé d'un pas (2 %), ou d'un coup jusqu'au silence ou au plein.
const REACH_EVERY: f32 = 0.25;
const REACH_STEP: f32 = 0.02;
const REACH_AGAIN: f32 = 3.0;

/// (v389) La distance `now` est-elle à redire à la page, qui a reçu `sent` ?
fn reach_changed(sent: f32, now: f32) -> bool {
    (now - sent).abs() >= REACH_STEP - 1e-4
        || ((now <= 0.0) != (sent <= 0.0))
        || ((now >= 1.0) != (sent >= 1.0))
}

/// (v389) Le son d'une page selon la distance (`g`, de 0 à 1 : `pa::tv_gain`), **sans jamais
/// toucher à son volume** : « la télé n'a pas le droit de dépasser le volume qu'elle a au
/// maximum » (Viendax, 29 novembre, 14 h 24). En v388, la distance réglait le volume du lecteur
/// (`setVolume`) : une vidéo que YouTube jouait à 25 % repartait à 90 % près de l'écran (et
/// YouTube le gardait pour la suite).
///
/// Maintenant, le son de chaque vidéo de la page passe par un gain (Web Audio :
/// `createMediaElementSource` → `GainNode`), multiplié par la distance : le volume du lecteur,
/// son curseur, celui des flèches (`volume_js`) restent le maximum. Seulement pour une vidéo
/// lisible par la page (`blob:` comme YouTube, la même origine, ou CORS) : une autre serait
/// rendue muette par le navigateur ; elle garde alors son son sans distance. La page
/// redonne le gain chaque seconde aux vidéos qui arrivent (Shorts, une autre balise). Le son
/// suivi par les machines (`captureStream`) est pris avant le gain : elles entendent la
/// vidéo de près, d'où qu'on soit.
pub fn reach_js(g: f32) -> String {
    let g = g.clamp(0.0, 1.0);
    format!(
        "(()=>{{const W=window;W.__mlb_g={g:.3};\
         if(!W.__mlb_gain){{W.__mlb_gain=()=>{{\
         const ok=m=>{{const s=m.currentSrc||m.src||'';if(!s)return false;\
         if(s.startsWith('blob:')||m.crossOrigin!=null)return true;\
         try{{return new URL(s,location.href).origin===location.origin;}}catch(e){{return false;}}}};\
         const g=W.__mlb_g;let C=W.__mlb_ac;\
         for(const m of document.querySelectorAll('video,audio')){{\
         if(m.__mlb_k===undefined){{if(g>=1||!ok(m))continue;\
         try{{if(!C)C=W.__mlb_ac=new (W.AudioContext||W.webkitAudioContext)();\
         const k=C.createGain();C.createMediaElementSource(m).connect(k);k.connect(C.destination);\
         m.__mlb_k=k;}}catch(e){{m.__mlb_k=null;}}}}\
         if(m.__mlb_k&&C){{if(C.state==='suspended')C.resume();\
         m.__mlb_k.gain.setTargetAtTime(g,C.currentTime,0.08);}}}}}};\
         setInterval(()=>W.__mlb_gain(),1000);}}\
         W.__mlb_gain();}})()"
    )
}

/// Ce qu'affiche un écran.
struct Tab {
    /// Adresse ouverte (rouverte si le navigateur est relancé).
    url: String,
    /// (v210) Adresse de la page, telle qu'elle la rapporte.
    addr: String,
    /// (v353) Volume de cet écran (0 à 1, les flèches haut et bas), pour soi seul ; redonné
    /// à chaque page qui s'ouvre (une vidéo suivante repart au volume du lecteur), et
    /// l'adresse à laquelle il l'a été.
    vol: f32,
    vol_pour: String,
    /// (v444) Le propriétaire de l'écran (son pseudo en minuscules, soi pour les siens ; vide :
    /// pas encore su) : ses télés ont le même volume (`Displays::change_volume`).
    owner: String,
    /// (v388) Le son de l'écran selon la distance (0 à 1, `pa::tv_gain` : à 48 blocs, deux
    /// fois plus loin par un haut-parleur voisin). (v389) La distance donnée en dernier à sa
    /// page (`reach_js`), pour quelle adresse, et le temps avant de pouvoir la redonner
    /// (`REACH_EVERY`).
    reach: f32,
    reach_sent: f32,
    reach_pour: String,
    reach_wait: f32,
    reach_again: f32,
    /// (v354) La vidéo de YouTube mise en plein écran (touche F) sur cette page ; (v391) où
    /// on en est, jusqu'à ce que la page le soit.
    plein: Plein,
    /// (v400) La page est en plein écran (son dernier état ; v401 : YouTube aussi), pour le
    /// journal.
    page_fs: bool,
    /// (v400) Images reçues du navigateur, et depuis quand aucune (secondes) : une vidéo qui
    /// joue sans image depuis `RECAPTURE_S` fait recréer la capture de son onglet.
    recues: u32,
    sans_image: f32,
    recapture_dans: f32,
    /// (v400) Ce que montre l'écran après son passage en plein écran : (depuis, images reçues
    /// alors, prochain cliché), voir `cliche_tele`.
    cliches: Option<(f32, u32, u8)>,
    /// Image affichée (BGRA), de taille `size`. (v439) Partagée avec le rendu, qui l'envoie à la
    /// carte sur son propre fil ; la page elle-même (`page`, sans copie) quand rien n'y est
    /// collé (ni volet, ni recherche, ni veille), voir `draw`.
    pixels: Arc<Vec<u8>>,
    size: (u32, u32),
    /// Dernière image de la page (BGRA) et sa taille ; vide tant qu'il n'y en a pas.
    page: Arc<Vec<u8>>,
    page_size: (u32, u32),
    /// (v398) Change à chaque nouvelle image de la page (les couleurs des machines).
    page_version: u64,
    /// (v398) Où est la vidéo dans la page (`vr` dans son état : gauche, haut, droite, bas,
    /// de 0 à 1) ; `None` : pas de vidéo dite (le lecteur du jeu, une page sans vidéo).
    video: Option<[f32; 4]>,
    /// Mire : temps de « lecture » (n'avance pas en pause) et pause.
    time: f32,
    paused: bool,
    /// Point visé (curseur), s'il y en a un, et dernier point envoyé au navigateur.
    cursor: Option<[f32; 2]>,
    /// (v243) Où le regard coupe le plan de l'écran, à toute distance (voir `Panneau`).
    ray: Option<[f32; 2]>,
    /// (v257) L'œil est à portée de main de l'écran (avec une marge pour repartir).
    pres: bool,
    sent: Option<(i32, i32)>,
    /// Dernier appui : point et âge (secondes).
    ripple: Option<([f32; 2], f32)>,
    /// Un champ de texte de la page a le focus.
    editing: bool,
    /// (v243) Temps (s) pendant lequel un champ de texte peut prendre le clavier : il ne le
    /// prend qu'après un clic du joueur dans la page, jamais de lui-même (une page qui met
    /// le focus dans sa barre de recherche en se chargeant ne vole pas les touches).
    typing_ok: f32,
    /// (v243) Après Entrée : le champ de texte perd le focus dans tant de secondes (le
    /// temps que la recherche parte), le clavier est déjà revenu au jeu.
    blur_in: Option<f32>,
    /// Un navigateur est lancé ou va l'être : sans page, l'écran montre qu'il charge
    /// (sinon, sa mire).
    loading: bool,
    /// La page peut défiler sous le curseur : vers le haut (1), vers le bas (2).
    scroll: u8,
    /// (v253) La file d'attente (v289 : le volet, bord gauche, toutes les pages) : voulue
    /// ouverte ; sur le lecteur, ce que la page dit montrer (la vidéo décalée), dernier
    /// ordre envoyé et depuis quand.
    panneau: Panneau,
    panel_open: bool,
    panel_page: Option<(bool, &'static str)>,
    panel_sent: Option<(bool, &'static str)>,
    panel_ago: f32,
    /// (v257) La recherche à côté, si elle est ouverte (ou en train de rentrer). (v353) Un
    /// bouton de site la rouvre toujours sur sa page d'accueil.
    cote: Option<Cote>,
    /// (v289) Le volet (son onglet), créé la première fois qu'on le fait venir.
    volet: Option<Volet>,
    /// (v289) Où en sont les glissements, de 0 à 1 (sans la douceur, voir [`doux`]) : le
    /// volet (`o`) et la recherche à côté (`s`).
    o: f32,
    s: f32,
    /// (v289) La file d'attente de l'écran (regarder ensemble), et si l'on est en ligne
    /// (en solo, pas de file : une vidéo cliquée s'ouvre). (v291) La playlist entière (vues,
    /// en cours, à suivre) et le rang de celle en cours.
    file: Vec<String>,
    pos: Option<usize>,
    /// (v291) Celle en cours est en pause (la page partie ailleurs, ou mise en pause) ;
    /// (v302) ou finie (un clic la relance).
    pause: bool,
    fini: bool,
    /// (v293) Largeur de mise en page demandée au navigateur pour la page (pixels de page) :
    /// moins que `PAGE_W` à côté du volet (v293 : un Short ; v294 : toute page sauf le
    /// lecteur), que la page se range à sa droite au lieu d'être dessous.
    largeur: u32,
    en_ligne: bool,
    /// (v492) L'écran prend toute l'image du jeu (`Displays::set_plein` ; à ne pas confondre
    /// avec `plein` : le plein écran du lecteur de YouTube dans sa page).
    grand: bool,
    /// (v257) Où est allé le dernier appui (v289 : la page, la recherche ou le volet).
    appui: Cible,
    /// (v213) Il y a une page précédente (1), une page suivante (2) : sans elles, les
    /// boutons retour et suivant sont grisés et ne font rien.
    history: u8,
    /// Page voulue ouverte (sinon en veille : dernière image assombrie) et images par
    /// seconde voulues (voir `Displays::schedule`) ; page ouverte dans le navigateur et
    /// images par seconde qui lui ont été demandées.
    want_awake: bool,
    want_fps: i32,
    /// (v243) Une vidéo joue dans la page (d'après son état) : vue, elle garde 60 images/s.
    playing: bool,
    /// (v377) Une publicité y joue (d'après son état) : les machines de soirée ne la suivent
    /// pas.
    ad: bool,
    /// (v243) Depuis combien de temps l'onglet voudrait moins d'images par seconde : une
    /// baisse n'est appliquée qu'au bout de `LOWER_AFTER` (un coup d'œil ailleurs ne fait
    /// pas chuter l'image d'une vidéo).
    lower_for: f32,
    opened: bool,
    fps_sent: i32,
    /// À redessiner (nouvelle image de la page, curseur déplacé…).
    dirty: bool,
    /// Change à chaque nouvelle image (le rendu ne renvoie que les nouvelles).
    version: u64,
}

impl Tab {
    fn new(url: &str) -> Self {
        let mut t = Self {
            url: url.to_string(),
            addr: url.to_string(),
            vol: 1.0,
            vol_pour: String::new(),
            owner: String::new(),
            reach: 1.0,
            reach_sent: 1.0,
            reach_pour: String::new(),
            reach_wait: 0.0,
            reach_again: 0.0,
            plein: Plein::default(),
            page_fs: false,
            recues: 0,
            sans_image: 0.0,
            recapture_dans: 0.0,
            cliches: None,
            pixels: Arc::default(),
            size: (W, H),
            page: Arc::default(),
            page_size: (0, 0),
            page_version: 0,
            video: None,
            time: 0.0,
            paused: false,
            cursor: None,
            ray: None,
            pres: false,
            sent: None,
            ripple: None,
            editing: false,
            typing_ok: 0.0,
            blur_in: None,
            loading: false,
            scroll: 0,
            panneau: Panneau::default(),
            panel_open: false,
            panel_page: None,
            panel_sent: None,
            panel_ago: 0.0,
            cote: None,
            volet: None,
            o: 0.0,
            s: 0.0,
            file: Vec::new(),
            pos: None,
            pause: false,
            fini: false,
            largeur: PAGE_W,
            en_ligne: false,
            grand: false,
            appui: Cible::Page,
            history: 0,
            want_awake: true,
            want_fps: FPS_DEFAULT,
            playing: false,
            ad: false,
            lower_for: 0.0,
            opened: false,
            fps_sent: 0,
            dirty: true,
            version: 0,
        };
        t.draw();
        t
    }

    fn update(&mut self, dt: f32) {
        // (v253) La file d'attente ; (v257) avec la recherche à côté, tout l'écran la garde
        // ouverte ; (v289) sur toutes les pages, depuis le bord gauche.
        // (v401) Ouverte ou non comme le joueur l'a voulu, plein écran ou pas (« le volet de
        // recherche de la playlist ne s'ouvre plus correctement », 17 h 53 : la v400 la
        // rentrait pendant le plein écran, et la page coincée en plein écran l'empêchait de
        // sortir).
        let etendu = self.cote.as_ref().is_some_and(|c| c.voulue);
        self.panel_open = self.panneau.target(self.cursor, self.ray, etendu, self.pres, dt);
        self.panel_ago += dt;
        // (v289) Le volet et la recherche glissent ; l'image est recollée à chaque pas.
        let pas = dt / GLISSE_S;
        let vers = |x: f32, v: bool| if v { (x + pas).min(1.0) } else { (x - pas).max(0.0) };
        let (o, s) = (vers(self.o, self.panel_open), vers(self.s, etendu));
        if (o, s) != (self.o, self.s) {
            (self.o, self.s) = (o, s);
            self.dirty = true;
        }
        // (v243) Le curseur et l'onde sont dessinés par le shader : la page
        // n'est pas redessinée (ni renvoyée à la carte graphique) quand ils bougent.
        if let Some((_, age)) = &mut self.ripple {
            *age += dt;
        }
        if self.ripple.is_some_and(|r| r.1 > RIPPLE_S) {
            self.ripple = None;
        }
        // Mire ou chargement animés (pas la veille, qui ne bouge pas).
        if self.page.is_empty() && !(self.loading && !self.want_awake) {
            if !self.paused {
                self.time += dt;
            }
            self.dirty = true;
        }
        if self.dirty {
            self.draw();
        }
    }

    fn draw(&mut self) {
        let asleep = !self.want_awake && self.loading;
        if self.page.is_empty() && asleep {
            self.draw_asleep();
        } else if self.page.is_empty() && self.loading {
            self.draw_loading();
        } else if self.page.is_empty() {
            self.draw_mire();
        } else if !asleep && self.bloc().is_none() {
            // (v439) Rien à coller ni à assombrir : l'image de l'écran est celle de la page,
            // partagée (avant, recopiée ici à chaque image de la vidéo : 3,6 Mo sur le fil des
            // images).
            self.size = self.page_size;
            self.pixels = self.page.clone();
        } else {
            self.size = self.page_size;
            // Une image à soi (pas celle de la page, ni une que le rendu tient encore).
            let mut px = Arc::try_unwrap(std::mem::take(&mut self.pixels)).unwrap_or_default();
            px.clear();
            px.extend_from_slice(&self.page);
            self.pixels = Arc::new(px);
            if !asleep {
                self.coller();
            }
            if asleep {
                // En veille : sa dernière image, assombrie.
                for px in Arc::make_mut(&mut self.pixels).chunks_exact_mut(4) {
                    px[0] /= 3;
                    px[1] /= 3;
                    px[2] /= 3;
                }
            }
        }
        // (v243) Le curseur et l'onde d'un appui ne sont plus dessinés ici mais par le
        // shader, au-dessus des boutons (voir `Displays::marks`).
        self.dirty = false;
        self.version += 1;
    }

    /// (v289) Le bloc du volet et de la recherche, en pixels de page : son bord droit `r`
    /// (il sort de la gauche jusque-là), sa largeur `b` (le volet, plus la recherche sortie)
    /// et ce qui est sorti de la recherche. `None` : rentré.
    fn bloc(&self) -> Option<(f32, f32, f32)> {
        let o = doux(self.o);
        if o <= 0.001 {
            return None;
        }
        let s = if self.cote.is_some() { doux(self.s) } else { 0.0 };
        let sorti = COTE_W as f32 * s;
        let b = VOLET_W as f32 + sorti;
        Some((o * b, b, sorti))
    }

    /// (v293) La page se range-t-elle à droite du volet (jamais dessous) ? Un Short ; (v294)
    /// toute page, demande du propriétaire (« le volet ne doit pas passer par-dessus Twitch,
    /// c'est Twitch qui réduit sa place ; corrige ailleurs aussi »). Sauf le lecteur, qui
    /// décale déjà sa vidéo lui-même (`lecteur.html`).
    fn range(&self) -> bool {
        !crate::watch::is_player(&self.addr)
    }

    /// (v293) Largeur de mise en page voulue pour la page : avec le volet ouvert, elle laisse
    /// la place du volet (et de la recherche ouverte).
    fn largeur_voulue(&self) -> u32 {
        if !(self.range() && self.panel_open) {
            return PAGE_W;
        }
        let cote = if self.cote.as_ref().is_some_and(|c| c.voulue) { COTE_W } else { 0 };
        PAGE_W - VOLET_W - cote
    }

    /// (v289) Colle le volet sur la gauche de l'image de la page, et la recherche à côté à
    /// sa droite (elle sort de sous lui en glissant : on en voit d'abord la droite). Sans
    /// image d'eux encore : sombre. (v293) Un Short (v294 : toute page sauf le lecteur) est
    /// d'abord décalé vers la droite d'autant que le bloc est sorti (la page, mise en page
    /// plus étroite, y tient).
    fn coller(&mut self) {
        let Some((r, b, sorti)) = self.bloc() else { return };
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        if self.range() && w > 0 && self.pixels.len() >= w * h * 4 {
            let k = w as f32 / PAGE_W as f32;
            let d = ((r * k).round() as usize).min(w);
            let n = (w - d).min((self.largeur as f32 * k).round() as usize);
            for ligne in Arc::make_mut(&mut self.pixels).chunks_exact_mut(w * 4).take(h) {
                ligne.copy_within(0..n * 4, d * 4);
                for p in ligne[(d + n) * 4..].chunks_exact_mut(4) {
                    p.copy_from_slice(&SOMBRE);
                }
            }
        }
        if sorti > 0.5 {
            if let Some(c) = self.cote.as_ref() {
                let (sw, sh) = (c.page_size.0 as usize, c.page_size.1 as usize);
                colle(Arc::make_mut(&mut self.pixels).as_mut_slice(), w, h, r - COTE_W as f32, r - sorti, r, &c.page, sw, sh);
            }
        }
        let g = r - b;
        let (src, sw, sh) = self.volet.as_ref().map_or((&[][..], 0, 0), |v| {
            (&v.page[..], v.page_size.0 as usize, v.page_size.1 as usize)
        });
        colle(Arc::make_mut(&mut self.pixels).as_mut_slice(), w, h, g, g, g + VOLET_W as f32, src, sw, sh);
    }

    /// (v289) Ce que vise le point `uv` de l'écran (la page, la recherche à côté, le volet),
    /// et son point dans la page de celui-là.
    fn cible(&self, uv: [f32; 2]) -> (Cible, (i32, i32)) {
        let p = page_point(uv);
        let Some((r, b, sorti)) = self.bloc() else {
            return (Cible::Page, p);
        };
        // (v293) Une page décalée à droite du bloc : le point dans la page.
        let p = if self.range() {
            let x = (uv[0].clamp(0.0, 1.0) * PAGE_W as f32 - r) as i32;
            (x.clamp(0, self.largeur as i32 - 1), p.1)
        } else {
            p
        };
        let x = uv[0].clamp(0.0, 1.0) * PAGE_W as f32;
        // Le point dans un onglet (`larg` pixels de page de large) dont la gauche est à `g`.
        let dans = |g: f32, larg: u32, taille: (u32, u32)| {
            let (sw, sh) = if taille.1 > 0 { taille } else { (larg, PAGE_H) };
            let k = sh as f32 / PAGE_H as f32;
            let sx = (((x - g) * k) as i32).clamp(0, sw as i32 - 1);
            let sy = ((p.1 as f32 * k) as i32).clamp(0, sh as i32 - 1);
            (sx, sy)
        };
        let g = r - b;
        if let Some(v) = self.volet.as_ref() {
            if x < g + VOLET_W as f32 {
                return (Cible::Volet, dans(g, VOLET_W, v.page_size));
            }
        }
        if let Some(c) = self.cote.as_ref().filter(|_| sorti > 0.5) {
            if x >= r - sorti && x < r {
                return (Cible::Cote, dans(r - COTE_W as f32, COTE_W, c.page_size));
            }
        }
        (Cible::Page, p)
    }

    /// Écran en veille sans image : fond sombre et deux barres « pause ».
    fn draw_asleep(&mut self) {
        self.size = (W, H);
        let size = self.size;
        let pixels = Arc::make_mut(&mut self.pixels);
        pixels.resize((W * H * 4) as usize, 0);
        for px in pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&[26, 22, 20, 255]);
        }
        let (cx, cy, h) = (W as i32 / 2, H as i32 / 2, H as i32 / 8);
        for y in cy - h / 2..cy + h / 2 {
            for x in (cx - h / 3..cx - h / 8).chain(cx + h / 8..cx + h / 3) {
                put(pixels, size, x, y, [110, 110, 110]);
            }
        }
    }

    /// Page en cours de chargement : fond sombre et arc qui tourne.
    fn draw_loading(&mut self) {
        self.size = (W, H);
        let size = self.size;
        let n = (W * H * 4) as usize;
        let pixels = Arc::make_mut(&mut self.pixels);
        pixels.resize(n, 0);
        for px in pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&[26, 22, 20, 255]);
        }
        let (cx, cy) = (W as f32 / 2.0, H as f32 / 2.0);
        let (radius, width) = (H as f32 / 9.0, H as f32 / 45.0);
        let start = self.time * 5.0;
        let reach = (radius + width) as i32 + 1;
        let tau = std::f32::consts::TAU;
        for y in cy as i32 - reach..=cy as i32 + reach {
            for x in cx as i32 - reach..=cx as i32 + reach {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if ((dx * dx + dy * dy).sqrt() - radius).abs() > width * 0.5 {
                    continue;
                }
                // Trois quarts de tour, plus clair vers la tête de l'arc.
                let a = (dy.atan2(dx) - start).rem_euclid(tau) / tau;
                if a < 0.75 {
                    let v = (90.0 + 165.0 * a / 0.75) as u8;
                    put(pixels, size, x, y, [v, v, v]);
                }
            }
        }
    }

    /// Mire de test : dégradé animé (figé et assombri en pause), barre de progression, et
    /// en pause un grand triangle « lecture ».
    fn draw_mire(&mut self) {
        self.size = (W, H);
        let size = self.size;
        let pixels = Arc::make_mut(&mut self.pixels);
        pixels.resize((W * H * 4) as usize, 0);
        let (w, h) = (W as i32, H as i32);
        let scroll = (self.time * 60.0) as i32;
        let bar = ((self.time / LOOP_S).fract() * w as f32) as i32;
        let dim: u8 = if self.paused { 2 } else { 1 };
        for y in 0..h {
            for x in 0..w {
                let (mut b, mut g, mut r) =
                    (30u8, (((x + y + scroll) / 3) % 256) as u8 / 2 + 20, 40u8);
                if y < 6 {
                    (b, g, r) = if x < bar {
                        (230, 230, 230)
                    } else {
                        (70, 70, 70)
                    };
                }
                put(pixels, size, x, y, [b / dim, g / dim, r / dim]);
            }
        }
        if self.paused {
            let (cx, cy) = (w / 2, h / 2);
            let tri = h / 5;
            for y in cy - tri / 2..cy + tri / 2 {
                for x in cx - tri / 3..cx + 2 * tri / 3 {
                    let dx = x - (cx - tri / 3);
                    if (y - cy).abs() < (tri - dx) / 2 {
                        put(pixels, size, x, y, [240, 240, 240]);
                    }
                }
            }
        }
    }

}

/// Écrit un pixel (BGR, opaque) dans une image de `size` ; ignoré hors de l'image.
fn put(pixels: &mut [u8], size: (u32, u32), x: i32, y: i32, bgr: [u8; 3]) {
    let (w, h) = (size.0 as i32, size.1 as i32);
    if x < 0 || y < 0 || x >= w || y >= h {
        return;
    }
    let i = ((y * w + x) * 4) as usize;
    if let Some(px) = pixels.get_mut(i..i + 4) {
        px.copy_from_slice(&[bgr[0], bgr[1], bgr[2], 255]);
    }
}

// ----------------------------------------------------------------------------
// Le navigateur : programme `minelib-browser` (Chromium, CEF), lancé à part.
// ----------------------------------------------------------------------------

/// Image reçue du navigateur : largeur, hauteur, pixels BGRA.
type Frame = (u32, u32, Vec<u8>);

/// Évènement d'un onglet du navigateur.
#[derive(Debug, PartialEq)]
enum Event {
    /// Un champ de texte a le focus (vrai) ou ne l'a plus (faux).
    Editing(bool),
    /// État de la page : `{"u":adresse,"t":temps,"p":pause,"a":pub,"i":vidéo}`.
    State(String),
    /// La page peut défiler sous la souris : vers le haut (1), vers le bas (2).
    Scroll(u8),
    /// (v205) Une page a été refusée par le filtre, avec sa raison (voir `filtre::Refus`
    /// du navigateur).
    Blocked(u8),
    /// (v213) Il y a une page précédente (1), une page suivante (2).
    History(u8),
    /// (v377) Le son de la vidéo de la page : graves, médiums, aigus (0 … 255).
    Sound([u8; 3]),
    /// (v253) Un ordre de la page pour le jeu (JSON : vidéo cliquée, vidéo retirée de la
    /// file d'attente).
    Ordre(String),
}

/// (v439) Images de page gardées pour y lire les suivantes (`Inbox::spare`) : deux écrans.
const SPARE_MAX: usize = 4;

/// Ce que le navigateur a envoyé depuis la dernière lecture : la dernière image de chaque
/// onglet et les évènements, dans l'ordre.
#[derive(Default)]
struct Inbox {
    frames: std::collections::HashMap<u32, Frame>,
    events: Vec<(u32, Event)>,
    /// (v439) Images de page dont le jeu n'a plus besoin, pour y lire les suivantes (au plus
    /// `SPARE_MAX`).
    spare: Vec<Vec<u8>>,
    /// Le flux du navigateur est fini (fermé, ou abîmé : on n'y lit plus rien).
    closed: bool,
}

/// Navigateur lancé à part : le jeu ne dépend jamais de CEF (sans le programme, les
/// écrans montrent leur mire) et un plantage de Chromium ne fait pas tomber le jeu.
/// On lui écrit des commandes (une par ligne) et il renvoie images et évènements.
struct Browser {
    child: Option<std::process::Child>,
    /// Ses commandes : l'entrée du programme ; (v502) sur Android, le tuyau du navigateur qui
    /// tourne dans le jeu (`edge::android`).
    stdin: Option<Box<dyn std::io::Write + Send>>,
    inbox: std::sync::Arc<std::sync::Mutex<Inbox>>,
    /// Lancé à cet instant.
    started: std::time::Instant,
}

/// Pourquoi le navigateur n'est pas lancé.
enum Launch {
    /// Pas installé.
    Absent,
    /// Le programme n'a pas pu être lancé.
    Failed,
}

impl Browser {
    /// Programme du navigateur : (v261) sous Windows, ce programme même (Edge, lancé avec
    /// `--navigateur-edge`) ; ailleurs, l'ancien navigateur Chromium, dossier `cef` à côté
    /// du jeu, sinon dans ses données.
    fn find() -> Option<std::path::PathBuf> {
        if cfg!(windows) {
            return std::env::current_exe().ok();
        }
        let name = if cfg!(windows) {
            "minelib-browser.exe"
        } else {
            "minelib-browser"
        };
        let near_exe = std::env::current_exe()
            .ok()
            .and_then(|e| Some(e.parent()?.join("cef").join(name)));
        let in_data = Some(minelib_assets::data_dir().join("cef").join(name));
        [near_exe, in_data]
            .into_iter()
            .flatten()
            .find(|p| p.is_file())
    }

    /// Lance le navigateur avec la session `cache` (0 : `cef-cache`, n : `cef-cache-<n+1>`).
    fn start(cache: u32, filtre: &str, volume: f32) -> Result<Self, Launch> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        if cfg!(any(target_os = "android", target_os = "ios")) {
            return Self::start_mobile(filtre, volume);
        }
        let exe = Self::find().ok_or(Launch::Absent)?;
        let data = minelib_assets::data_dir();
        let logs = data.join("logs");
        let _ = std::fs::create_dir_all(&logs);
        // (v208) En ligne, une session à part : celle du solo (et son compte) n'y était pas.
        // (v243) On peut s'y connecter à un compte (jeu interdit aux moins de 18 ans).
        // (v251) Une seule session, en solo comme en ligne (demande du propriétaire) : on
        // reste connecté à YouTube en passant de l'un à l'autre. Rien n'en sort : chaque
        // joueur a son navigateur, et « regarder ensemble » ne partage qu'un numéro de
        // vidéo ; le compte (et le Premium) ne sert qu'à celui à qui il est.
        // (v370) Tout public et 12 ans (`parental::web_ouvert`) : la liste blanche, YouTube en
        // mode restreint strict, aucune connexion à un compte, dans une session à part (pas
        // celle où un adulte se serait connecté à son compte).
        // (v379) 12 ans (`douze`) : pareil, mais un compte Google permis, dans sa propre session
        // (ni celle de l'adulte, ni celle du tout public, où l'on ne se connecte jamais).
        let douze = filtre.starts_with("douze");
        let famille = filtre.starts_with("famille") || douze;
        let compte = !filtre.starts_with("famille");
        let en_ligne = filtre.ends_with("en_ligne");
        // (v261) La session d'Edge, à part de celle de l'ancien Chromium.
        let base = match (cfg!(windows), famille, douze) {
            (true, false, _) => "ecrans-edge",
            (true, true, false) => "ecrans-edge-famille",
            (true, true, true) => "ecrans-edge-12",
            (false, false, _) => "cef-cache",
            (false, true, false) => "cef-cache-famille",
            (false, true, true) => "cef-cache-12",
        };
        let session = match cache {
            0 => base.to_string(),
            n => format!("{base}-{}", n + 1),
        };
        // (v208) Les listes de l'UT1 (sites pour enfants, liste noire), rafraîchies une fois
        // par jour.
        crate::filtres::rafraichir(data.join("filtres"));
        // Sa sortie d'erreur, ajoutée au journal (vidé au-delà de 256 Ko).
        let path = logs.join("navigateur-sortie.log");
        let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024);
        let stderr = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!big)
            .truncate(big)
            .open(&path)
            .map(|mut f| {
                let _ = writeln!(f, "=== lancement du navigateur (session {session}) ===");
                Stdio::from(f)
            })
            .unwrap_or_else(|_| Stdio::null());
        let mut cmd = Command::new(&exe);
        // (v261) Le jeu lui-même, en navigateur des écrans (Edge).
        if cfg!(windows) {
            cmd.arg(crate::edge::ARG);
        }
        cmd.arg("--width")
            .arg(PAGE_W.to_string())
            .arg("--height")
            .arg(PAGE_H.to_string())
            // Session du navigateur (connexion à YouTube, cookies) : la sienne, ici.
            .arg("--cache")
            .arg(data.join(&session))
            .arg("--log")
            .arg(logs.join("navigateur.log"))
            // Qu'il dise où la page peut défiler (la molette n'y va que si elle y sert).
            .arg("--scroll")
            // (v205) Filtrage des pages et SafeSearch. (v243) Le jeu est interdit aux moins
            // de 18 ans : la liste noire partout (le web sauf les interdits), sans mode
            // restreint de YouTube, connexion à un compte permise. Les listes sont dans
            // `.minelib\\filtres`.
            .arg("--filtre")
            .arg(match (famille, en_ligne) {
                (true, _) => "blanche",
                (false, true) => "noire",
                (false, false) => filtre,
            })
            .arg("--listes")
            .arg(data.join("filtres"))
            .arg("--restreint")
            .arg(if famille { "strict" } else { "non" })
            .args((!compte).then_some("--sans-compte"))
            // (v246) En solo, le site complet de YouTube, pas le lecteur embarqué (demande
            // du propriétaire).
            .args((!en_ligne).then_some("--site-complet"))
            // (v213) Le volume des écrans dès le lancement, sans un éclat de son avant.
            .arg("--volume")
            .arg(volume_pct(volume).to_string())
            // (v444) La carte où le jeu dessine : la capture des pages et Edge vont sur une
            // autre (« la playlist de la télé peut avoir des ralentissements sur mon PC fixe »).
            .args(
                crate::gpu_report::render_gpu()
                    .map(|c| ["--carte-du-jeu".to_string(), c])
                    .into_iter()
                    .flatten(),
            )
            .current_dir(exe.parent().ok_or(Launch::Absent)?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Pas de fenêtre de console.
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log::warn!(
                    "écrans vidéo : navigateur non lancé ({}) : {e}",
                    exe.display()
                );
                return Err(Launch::Failed);
            }
        };
        let stdin = child
            .stdin
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Write + Send>);
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Launch::Failed);
        };
        let inbox = std::sync::Arc::new(std::sync::Mutex::new(Inbox::default()));
        let slot = inbox.clone();
        let reader = std::thread::Builder::new()
            .name("navigateur".into())
            .spawn(move || {
                read_records(stdout, slot.clone());
                if let Ok(mut i) = slot.lock() {
                    i.closed = true;
                }
            });
        if reader.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Launch::Failed);
        }
        log::info!(
            "écrans vidéo : navigateur lancé ({}, session {session})",
            exe.display()
        );
        Ok(Self {
            child: Some(child),
            stdin,
            inbox,
            started: std::time::Instant::now(),
        })
    }

    /// (v502) Android : « je ne vois pas les sites internet sur l'écran, tout doit fonctionner
    /// comme sur PC » (Viendax, 12 décembre). Le navigateur n'est pas un autre programme : il
    /// tourne dans le jeu (`edge::android`, un WebView d'Android par écran), avec le même
    /// protocole, par deux tuyaux. Le contenu tout public et 12 ans garde la mire : le mode
    /// restreint de YouTube ne se règle pas dans le WebView d'Android (voir `edge::android`).
    /// (v515) Et sur iPhone et iPad (`edge::ios`, un WKWebView par écran) : « l'écran
    /// fonctionne pas » (Viendax, 12 décembre, 23 h 03).
    fn start_mobile(filtre: &str, volume: f32) -> Result<Self, Launch> {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let systeme = if cfg!(target_os = "ios") {
                "iPhone"
            } else {
                "Android"
            };
            if filtre.starts_with("famille") || filtre.starts_with("douze") {
                log::info!(
                    "écrans vidéo : sur {systeme}, pas encore de pages pour le contenu tout public \
                     et 12 ans (le mode restreint de YouTube ne s'y règle pas) : mires affichées"
                );
                // (v529) Dit sous le réticule (`Displays::sans_page`).
                return Err(Launch::Absent);
            }
            let en_ligne = filtre.ends_with("en_ligne");
            let data = minelib_assets::data_dir();
            crate::filtres::rafraichir(data.join("filtres"));
            let mut args: Vec<String> = [
                "--width".to_string(),
                PAGE_W.to_string(),
                "--height".to_string(),
                PAGE_H.to_string(),
                "--scroll".to_string(),
                "--filtre".to_string(),
                if en_ligne { "noire" } else { filtre }.to_string(),
                "--listes".to_string(),
                data.join("filtres").to_string_lossy().into_owned(),
                "--restreint".to_string(),
                "non".to_string(),
                "--volume".to_string(),
                volume_pct(volume).to_string(),
            ]
            .into();
            if !en_ligne {
                args.push("--site-complet".to_string());
            }
            let (ordres_lus, ordres) = std::io::pipe().map_err(|_| Launch::Failed)?;
            let (sortie, sortie_ecrite) = std::io::pipe().map_err(|_| Launch::Failed)?;
            #[cfg(target_os = "android")]
            let lance = crate::edge::android::lancer(args, ordres_lus, sortie_ecrite);
            #[cfg(target_os = "ios")]
            let lance = crate::edge::ios::lancer(args, ordres_lus, sortie_ecrite);
            if let Err(e) = lance {
                log::warn!("écrans vidéo : navigateur de {systeme} non lancé : {e}");
                souci_navigateur(format!("navigateur non lancé ({e})"));
                return Err(Launch::Failed);
            }
            let inbox = std::sync::Arc::new(std::sync::Mutex::new(Inbox::default()));
            let slot = inbox.clone();
            std::thread::Builder::new()
                .name("navigateur".into())
                .spawn(move || {
                    read_records(sortie, slot.clone());
                    if let Ok(mut i) = slot.lock() {
                        i.closed = true;
                    }
                })
                .map_err(|_| Launch::Failed)?;
            log::info!(
                "écrans vidéo : navigateur de {systeme} lancé (un {} par écran)",
                if cfg!(target_os = "ios") {
                    "WKWebView"
                } else {
                    "WebView"
                }
            );
            Ok(Self {
                child: None,
                stdin: Some(Box::new(ordres)),
                inbox,
                started: std::time::Instant::now(),
            })
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let _ = (filtre, volume);
            Err(Launch::Absent)
        }
    }

    /// Envoie une commande ; `false` si le navigateur ne l'a pas reçue.
    fn send(&mut self, line: &str) -> bool {
        use std::io::Write;
        let Some(stdin) = self.stdin.as_mut() else {
            return false;
        };
        writeln!(stdin, "{line}")
            .and_then(|_| stdin.flush())
            .is_ok()
    }

    /// Ce qui est arrivé depuis l'appel précédent.
    fn take(&self) -> (std::collections::HashMap<u32, Frame>, Vec<(u32, Event)>) {
        match self.inbox.lock() {
            Ok(mut i) => (std::mem::take(&mut i.frames), std::mem::take(&mut i.events)),
            Err(_) => Default::default(),
        }
    }

    /// (v439) Rend au fil du navigateur des images dont le jeu n'a plus besoin (il y lira les
    /// suivantes), au plus `SPARE_MAX` gardées.
    fn recycle(&self, olds: impl Iterator<Item = Vec<u8>>) {
        let mut olds = olds.peekable();
        if olds.peek().is_none() {
            return;
        }
        if let Ok(mut i) = self.inbox.lock() {
            for v in olds {
                if i.spare.len() < SPARE_MAX {
                    i.spare.push(v);
                }
            }
        }
    }

    /// Le navigateur s'est-il arrêté (ou son flux est-il fini, abîmé) ? Son code de sortie
    /// (2 : CEF n'a pas démarré, sa session est sans doute tenue par un autre) et depuis
    /// combien de temps il tournait (secondes). Un navigateur dont le flux est abîmé est
    /// arrêté.
    fn ended(&mut self) -> Option<(Option<i32>, f32)> {
        let ran = self.started.elapsed().as_secs_f32();
        // (v502) Le navigateur d'Android, dans le jeu : arrêté quand son flux est fini.
        let Some(child) = self.child.as_mut() else {
            let closed = self.inbox.lock().map_or(true, |i| i.closed);
            return closed.then_some((None, ran));
        };
        if let Ok(Some(status)) = child.try_wait() {
            return Some((status.code(), ran));
        }
        let closed = self.inbox.lock().map_or(true, |i| i.closed);
        if !closed {
            return None;
        }
        // Flux fini mais programme vivant : on attend un peu qu'il sorte, puis on l'arrête.
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            if let Ok(Some(status)) = child.try_wait() {
                return Some((status.code(), ran));
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Some((None, ran))
    }
}

impl Drop for Browser {
    /// Fermeture sans bloquer le jeu : on demande au navigateur de quitter, puis on
    /// l'arrête s'il traîne.
    ///
    /// Tant qu'il se ferme, `CLOSING` le compte : aucun autre n'est lancé avant (il
    /// prendrait sa session, encore tenue).
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        let _ = self.send("quit");
        let stdin = self.stdin.take();
        let Some(mut child) = self.child.take() else {
            return;
        };
        let close = move || {
            drop(stdin);
            let mut gone = false;
            for _ in 0..60 {
                if !matches!(child.try_wait(), Ok(None)) {
                    gone = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            if !gone {
                let _ = child.kill();
                let _ = child.wait();
            }
            // Ses sous-processus lâchent la session juste après lui.
            std::thread::sleep(std::time::Duration::from_millis(300));
            CLOSING.fetch_sub(1, Ordering::AcqRel);
        };
        CLOSING.fetch_add(1, Ordering::AcqRel);
        let spawned = std::thread::Builder::new()
            .name("navigateur (fin)".into())
            .spawn(close);
        if spawned.is_err() {
            // (Fil impossible : on n'attend pas, il est compté fermé.)
            CLOSING.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// Lit ce que le navigateur envoie : des enregistrements de 16 octets (étiquette, onglet,
/// `a`, `b` : u32 petit-boutistes) suivis de leurs données — `MLBF` image `a` × `b` BGRA,
/// `MLBK` champ de texte actif (`a`), `MLBS` état de la page (`a` octets). S'arrête à la
/// fin du flux (navigateur fermé).
fn read_records(mut out: impl std::io::Read, inbox: std::sync::Arc<std::sync::Mutex<Inbox>>) {
    let mut head = [0u8; 16];
    let u = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    loop {
        if out.read_exact(&mut head).is_err() {
            return;
        }
        let (id, a, b) = (u(&head[4..8]), u(&head[8..12]), u(&head[12..16]));
        match &head[..4] {
            b"MLBF" => {
                if a == 0 || b == 0 || a > 4096 || b > 4096 {
                    log::warn!("écrans vidéo : image du navigateur de taille invalide ({a} × {b})");
                    return;
                }
                // (v439) Dans une image rendue par le jeu, s'il y en a une (elle est réécrite en
                // entier) : sinon une nouvelle.
                let n = (a * b * 4) as usize;
                let mut px = inbox.lock().ok().and_then(|mut i| i.spare.pop()).unwrap_or_default();
                if px.len() != n {
                    px.clear();
                    px.resize(n, 0);
                }
                if out.read_exact(&mut px).is_err() {
                    return;
                }
                if let Ok(mut i) = inbox.lock() {
                    // (v439) Une image que le jeu n'a pas prise à temps : gardée pour la suivante.
                    if let Some((_, _, old)) = i.frames.insert(id, (a, b, px)) {
                        if i.spare.len() < SPARE_MAX {
                            i.spare.push(old);
                        }
                    }
                }
            }
            b"MLBK" => {
                if let Ok(mut i) = inbox.lock() {
                    i.events.push((id, Event::Editing(a != 0)));
                }
            }
            b"MLBW" => {
                if let Ok(mut i) = inbox.lock() {
                    i.events.push((id, Event::Scroll((a & 3) as u8)));
                }
            }
            // (v213) Page précédente (`a` & 1), page suivante (`a` & 2).
            b"MLBH" => {
                if let Ok(mut i) = inbox.lock() {
                    i.events.push((id, Event::History((a & 3) as u8)));
                }
            }
            // (v205) Page refusée : `a` est la raison. L'adresse reste au journal du
            // navigateur (`navigateur-sortie.log`) : le jeu n'a pas à l'afficher.
            b"MLBX" => {
                if let Ok(mut i) = inbox.lock() {
                    i.events.push((id, Event::Blocked((a & 0xff) as u8)));
                }
            }
            // (v377) Le son de la vidéo : `a` porte ses trois bandes, un octet chacune.
            b"MLBA" => {
                if let Ok(mut i) = inbox.lock() {
                    let b = a.to_le_bytes();
                    i.events.push((id, Event::Sound([b[0], b[1], b[2]])));
                }
            }
            b"MLBO" => {
                if a > 512 {
                    log::warn!("écrans vidéo : ordre de page trop long ({a} octets)");
                    return;
                }
                let mut data = vec![0u8; a as usize];
                if out.read_exact(&mut data).is_err() {
                    return;
                }
                if let Ok(mut i) = inbox.lock() {
                    i.events.push((id, Event::Ordre(String::from_utf8_lossy(&data).into_owned())));
                }
            }
            b"MLBS" => {
                if a > 1 << 16 {
                    log::warn!("écrans vidéo : état de page trop long ({a} octets)");
                    return;
                }
                let mut data = vec![0u8; a as usize];
                if out.read_exact(&mut data).is_err() {
                    return;
                }
                if let Ok(mut i) = inbox.lock() {
                    i.events.push((
                        id,
                        Event::State(String::from_utf8_lossy(&data).into_owned()),
                    ));
                }
            }
            _ => {
                log::warn!("écrans vidéo : flux du navigateur invalide");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {

    /// (v442) Les écrans d'un joueur le suivent de sa copie en ligne à la carte où il rejoue son
    /// monde (réveillé par le relais), une seule fois : jamais par-dessus des écrans déjà posés
    /// ou cassés là, jamais depuis un dossier sans écran.
    #[test]
    fn a_players_screens_follow_him_once_to_the_folder_he_now_plays_in() {
        use super::{carry_over, load, save, Placed, FILE};
        let root = std::env::temp_dir().join(format!("minelib-ecrans-{}", rand::random::<u32>()));
        let (src, dst, vide) = (root.join("en_ligne"), root.join("maps"), root.join("vide"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&vide).unwrap();
        let ecran = Placed {
            block: [3, 70, -4],
            normal: [0, 0, 1],
            facing: [0, 0, 1],
            size: 2,
        };
        save(&src, &[ecran], [0; 3]);
        assert_eq!(carry_over(&src, &src), None, "le même dossier");
        assert_eq!(carry_over(&vide, &dst), None, "rien à reprendre");
        assert_eq!(carry_over(&src, &dst), Some(1));
        assert_eq!(load(&dst, [0; 3]), vec![ecran]);
        // Cassé là-bas depuis (le fichier reste, sans écran) : jamais repris de nouveau.
        save(&dst, &[], [0; 3]);
        assert!(dst.join(FILE).exists());
        assert_eq!(carry_over(&src, &dst), None);
        assert!(load(&dst, [0; 3]).is_empty());
        // Un fichier d'écrans sans écran : rien à reprendre non plus.
        save(&vide, &[], [0; 3]);
        assert_eq!(carry_over(&vide, &root.join("autre")), None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v389) « La télé n'a pas le droit de dépasser le volume qu'elle a au maximum » : la
    /// distance ne règle qu'un gain (Web Audio), jamais le volume du lecteur, et ce gain ne
    /// passe jamais 1. Elle est redite à chaque pas de 2 %, et quand elle coupe ou rend tout le
    /// son. (Le script lui-même est essayé dans Node avec une fausse page :
    /// `the_distance_gain_script_runs_in_a_page`.)
    #[test]
    fn the_distance_never_raises_a_page_volume() {
        let js = reach_js(0.42);
        assert!(js.contains("W.__mlb_g=0.420"), "{js}");
        for never in ["setVolume", ".volume=", "unMute"] {
            assert!(!js.contains(never), "{never}");
        }
        assert!(js.contains("createGain") && js.contains("createMediaElementSource"));
        assert!(reach_js(3.0).contains("W.__mlb_g=1.000"));
        assert!(reach_js(-1.0).contains("W.__mlb_g=0.000"));
        assert!(!reach_changed(0.50, 0.51));
        assert!(reach_changed(0.50, 0.52));
        assert!(reach_changed(0.01, 0.0));
        assert!(reach_changed(0.99, 1.0));
        assert!(!reach_changed(1.0, 1.0));
    }

    /// (v389) Le script de la distance dans une fausse page (Node, s'il est là) : une vidéo de
    /// YouTube (`blob:`) passe par un gain réglé à la distance, une seule fois branchée ; une
    /// vidéo d'un autre site sans CORS n'est pas touchée (le navigateur la rendrait muette) ;
    /// à 1, rien n'est branché ; une vidéo arrivée après prend le gain à la seconde suivante.
    #[test]
    fn the_distance_gain_script_runs_in_a_page() {
        let Ok(out) = std::process::Command::new("node").arg("--version").output() else {
            eprintln!("Node absent : essai sauté");
            return;
        };
        if !out.status.success() {
            return;
        }
        let page = format!(
            r#"
const log=[];let timers=[];
class Gain{{constructor(){{this.gain={{v:1,setTargetAtTime:(x)=>{{this.gain.v=x;log.push('g'+x);}}}};}}connect(){{}}}}
class AC{{constructor(){{this.state='running';this.currentTime=0;log.push('ac');}}createGain(){{return new Gain();}}
createMediaElementSource(m){{if(m.src.startsWith('https://autre'))throw new Error('x');log.push('src:'+m.id);return {{connect(k){{m.k2=k;}}}};}}
resume(){{}}}}
const vids=[{{id:'yt',src:'blob:https://www.youtube.com/1',currentSrc:'blob:https://www.youtube.com/1',crossOrigin:null}},
{{id:'cdn',src:'https://cdn.example/v.mp4',currentSrc:'https://cdn.example/v.mp4',crossOrigin:null}}];
global.window=global;global.AudioContext=AC;global.location={{href:'https://www.youtube.com/watch?v=x',origin:'https://www.youtube.com'}};
global.document={{querySelectorAll:()=>vids}};global.setInterval=(f)=>{{timers.push(f);}};
{one};
{two};
{full};
vids.push({{id:'short',src:'blob:https://www.youtube.com/2',currentSrc:'blob:https://www.youtube.com/2',crossOrigin:null}});
timers.forEach(f=>f());
console.log(JSON.stringify({{log,yt:vids[0].k2&&vids[0].k2.gain.v,cdn:vids[1].__mlb_k,short:vids[2].k2&&vids[2].k2.gain.v,timers:timers.length}}));
"#,
            one = reach_js(0.5),
            two = reach_js(0.25),
            full = reach_js(1.0),
        );
        let dir = std::env::temp_dir().join(format!("mlb_reach_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("page.js");
        std::fs::write(&file, page).unwrap();
        let out = std::process::Command::new("node").arg(&file).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        // Branchée une fois, à 0,5 puis 0,25 puis 1 (rendue entière).
        let log: Vec<&str> = v["log"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(log.iter().filter(|x| x.starts_with("src:yt")).count(), 1, "{log:?}");
        assert!(log.contains(&"g0.5") && log.contains(&"g0.25"), "{log:?}");
        assert_eq!(v["yt"].as_f64(), Some(1.0));
        // L'autre site n'est pas touché ; la vidéo arrivée après prend le gain (à 1 : rien à
        // brancher).
        assert!(v["cdn"].is_null(), "{v}");
        assert!(v["short"].is_null(), "à 1, rien n'est branché : {v}");
        assert_eq!(v["timers"].as_u64(), Some(1), "une seule boucle par page");
    }

    #[test]
    fn on_sait_quelle_part_de_l_ecran_est_a_l_image() {
        use glam::Mat4;
        let a = ScreenAnchor {
            center: [0.0, 0.0, -4.0],
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            size: [2.0, 1.125],
            reveal: [0.0; 2],
            cursor: [0.0; 4],
            ripple: [0.0, 0.0, -1.0, 0.0],
        };
        let proj = Mat4::perspective_infinite_reverse_rh(70f32.to_radians(), 16.0 / 9.0, 0.05);
        let face = proj * Mat4::look_to_rh(Vec3::ZERO, -Vec3::Z, Vec3::Y);
        assert_eq!(visible_part(&a, face), 1.0);
        let dos = proj * Mat4::look_to_rh(Vec3::ZERO, Vec3::Z, Vec3::Y);
        assert_eq!(visible_part(&a, dos), 0.0);
        // Tout près, décalé : le bord droit de l'image passe au milieu de l'écran (à 1 bloc,
        // l'image fait 2 × 1,245 de large), donc à peu près sa moitié est à l'image.
        let pres = ScreenAnchor { center: [0.0, 0.0, -1.0], ..a };
        let bord = proj * Mat4::look_to_rh(Vec3::new(-1.245, 0.0, 0.0), -Vec3::Z, Vec3::Y);
        let part = visible_part(&pres, bord);
        assert!((0.4..0.65).contains(&part), "{part}");
    }

    #[test]
    fn la_page_dit_son_adresse() {
        let u = format!("{}?v=dQw4w9WgXcQ", crate::watch::LECTEUR);
        let json = format!(r#"{{"u":"{u}","t":1,"p":false,"a":false,"i":"dQw4w9WgXcQ"}}"#);
        assert_eq!(page_address(&json), Some(u));
        assert_eq!(page_address("{}"), None);
        assert_eq!(page_address("pas du json"), None);
    }

    #[test]
    fn seul_l_ecran_regarde_a_plus_de_moitie_demarre_seul() {
        let mut d = Displays::new();
        d.look(Some((7, 0.4)), 0.1);
        assert_eq!(d.regarde, None);
        d.look(Some((7, 0.8)), 0.1);
        assert_eq!(d.regarde, Some(7));
        d.look(Some((9, 0.9)), 0.1);
        assert_eq!(d.regarde, Some(9));
        d.look(None, 0.1);
        assert_eq!(d.regarde, None);
    }

    use super::*;

    /// Écran sur la face +Z du bloc (0, 1, 0) : regarde vers +Z.
    fn wall() -> Placed {
        Placed::new([0, 1, 0], [0, 0, 1], Vec3::new(0.5, 1.5, 6.0), NORMAL)
    }

    #[test]
    fn vise_le_centre_et_les_coins() {
        let a = wall().anchor();
        let c = Vec3::from(a.center);
        let eye = c + Vec3::Z * 5.0;
        let (t, uv) = aim(&a, eye, Vec3::NEG_Z, 32.0).unwrap();
        assert!((t - 5.0).abs() < 1e-4);
        assert!((uv[0] - 0.5).abs() < 1e-5 && (uv[1] - 0.5).abs() < 1e-5);
        // Vers le coin haut-gauche : (0, 0).
        let corner = c + Vec3::new(-1.99, 1.12, 0.0);
        let (_, tl) = aim(&a, eye, (corner - eye).normalize(), 32.0).unwrap();
        assert!(tl[0] < 0.01 && tl[1] < 0.01, "{tl:?}");
    }

    #[test]
    fn rate_par_le_dos_trop_loin_ou_a_cote() {
        let a = wall().anchor();
        let c = Vec3::from(a.center);
        assert!(aim(&a, c - Vec3::Z * 5.0, Vec3::Z, 32.0).is_none());
        assert!(aim(&a, c + Vec3::Z * 5.0, Vec3::NEG_Z, 3.0).is_none());
        assert!(aim(&a, c + Vec3::new(5.0, 0.0, 5.0), Vec3::NEG_Z, 32.0).is_none());
    }

    #[test]
    fn hitbox_collee_au_mur_et_de_la_taille_de_l_ecran() {
        let (mn, mx) = wall().hitbox();
        // Face +Z du bloc (0,1,0) : z = 1. La hitbox part de la face, épaisseur THICK.
        assert!((mn.z - 1.0).abs() < 1e-5 && (mx.z - (1.0 + THICK)).abs() < 1e-5);
        assert!((mx.x - mn.x - WIDTH).abs() < 1e-5 && (mx.y - mn.y - HEIGHT).abs() < 1e-5);
    }

    /// (v220) Un écran debout (posé au sol) se touche aussi par derrière et par le côté
    /// (sa hitbox) ; sa page, seulement de face.
    #[test]
    fn la_hitbox_se_touche_aussi_par_derriere() {
        // Sol : face +Y du bloc (0, 0, 0), le joueur en (0,5 ; 2 ; 9) : l'écran le regarde
        // (vers +Z).
        let f = Placed::new([0, 0, 0], [0, 1, 0], Vec3::new(0.5, 2.0, 9.0), NORMAL);
        let (mn, mx) = f.hitbox();
        let mid = (mn + mx) * 0.5;
        let a = f.anchor();
        // De face : la page (point visé dans 0..1).
        let eye = mid + Vec3::Z * 3.0;
        assert!(aim(&a, eye, -Vec3::Z, 10.0).is_some());
        // Par derrière : pas la page, mais la hitbox, à la bonne distance.
        let eye = mid - Vec3::Z * 3.0;
        assert!(aim(&a, eye, Vec3::Z, 10.0).is_none());
        let t = aim_box(mn, mx, eye, Vec3::Z, 10.0).expect("touchée par derrière");
        assert!((t - (3.0 - (mx.z - mn.z) * 0.5)).abs() < 1e-3, "{t}");
        // Par le côté, et pas au-delà de la portée ni à côté.
        assert!(aim_box(mn, mx, mid + Vec3::X * 4.0, -Vec3::X, 10.0).is_some());
        assert!(aim_box(mn, mx, mid + Vec3::X * 4.0, -Vec3::X, 1.0).is_none());
        assert!(aim_box(mn, mx, mid + Vec3::new(4.0, 5.0, 0.0), -Vec3::X, 10.0).is_none());
    }

    #[test]
    fn quatre_tailles_le_bas_au_point_pose() {
        for (size, k) in SIZES.iter().enumerate() {
            let size = size as u8;
            // Mur : face +Z du bloc (0, 5, 0). Bas de l'écran au bas du bloc (y = 5),
            // centré sur le bloc en largeur.
            let w = Placed::new([0, 5, 0], [0, 0, 1], Vec3::new(0.5, 6.0, 9.0), size);
            let (mn, mx) = w.hitbox();
            assert!((mn.y - 5.0).abs() < 1e-4, "taille {size} : bas {mn:?}");
            assert!((mx.y - mn.y - HEIGHT * k).abs() < 1e-4);
            assert!((mx.x - mn.x - WIDTH * k).abs() < 1e-4);
            assert!(((mn.x + mx.x) * 0.5 - 0.5).abs() < 1e-4);
            // Sol : face +Y du bloc (0, 0, 0). Bas de l'écran sur le sol (y = 1).
            let f = Placed::new([0, 0, 0], [0, 1, 0], Vec3::new(0.5, 2.0, 9.0), size);
            let (mn, mx) = f.hitbox();
            assert!((mn.y - 1.0).abs() < 0.05, "taille {size} : sol {mn:?}");
            assert!((mx.y - mn.y - HEIGHT * k).abs() < 1e-4);
        }
        assert_eq!(dims(0), (2.0, 1.125));
        assert_eq!(dims(3), (32.0, 18.0));
    }

    #[test]
    fn debout_sur_un_sol_face_au_joueur_sur_un_axe() {
        // Sol (face +Y du bloc (0,0,0)), joueur surtout vers -X : l'écran regarde -X.
        let s = Placed::new([0, 0, 0], [0, 1, 0], Vec3::new(-6.0, 2.0, 1.0), NORMAL);
        assert_eq!(s.facing, [-1, 0, 0]);
        let (mn, _) = s.hitbox();
        assert!((mn.y - 1.0).abs() < 0.05, "posé sur le sol : {mn:?}");
    }

    #[test]
    fn enregistre_et_relit() {
        let dir = std::env::temp_dir().join(format!("minelib-ecrans-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = vec![
            wall(),
            Placed::new([3, 0, 2], [0, 1, 0], Vec3::new(3.5, 2.0, 9.0), 3),
            Placed::new([5, 0, 2], [1, 0, 0], Vec3::new(9.0, 2.0, 2.0), 0),
        ];
        save(&dir, &list, [0; 3]);
        assert_eq!(load(&dir, [0; 3]), list);
        // (v309) Loin du centre du monde : écrits à leur place absolue, relus depuis l'origine
        // de la partie (une autre ici).
        let far = [16_777_216, 0, -4_096];
        save(&dir, &list, far);
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(text.contains("16777216 1 -4096"), "{text}");
        let back = load(&dir, [16_773_120, 0, 0]);
        assert_eq!(back[0].block, [4_096, list[0].block[1], -4_096]);
        assert_eq!(load(&dir, far), list);
        // Fichier d'avant les tailles (9 nombres) : écrans normaux.
        std::fs::write(dir.join(FILE), "0 1 0 0 0 1 0 0 1\n").unwrap();
        assert_eq!(load(&dir, [0; 3]), vec![wall()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn une_tele_sans_image_dit_pourquoi() {
        // (v529) « Toujours pas de navigateur sur l'écran » : pourquoi, en mots.
        let mut d = Displays::new();
        d.tabs.insert(1, Tab::new(HOME_URL));
        assert_eq!(d.sans_page(2), None, "pas de télé");
        // Le navigateur se lance : rien avant `SANS_PAGE_S`, puis ce qu'on sait.
        d.tabs.get_mut(&1).unwrap().sans_image = 1.0;
        assert_eq!(d.sans_page(1), None);
        d.tabs.get_mut(&1).unwrap().sans_image = SANS_PAGE_S + 1.0;
        souci_navigateur_fini();
        assert_eq!(
            d.sans_page(1).as_deref(),
            Some("le navigateur des télés se lance")
        );
        souci_navigateur("la page ne s'ouvre pas (hors ligne)");
        assert_eq!(
            d.sans_page(1).as_deref(),
            Some("le navigateur des télés se lance : la page ne s'ouvre pas (hors ligne)")
        );
        // Pas de navigateur : dit tout de suite.
        souci_navigateur_fini();
        d.absent = true;
        d.tabs.get_mut(&1).unwrap().sans_image = 0.0;
        assert_eq!(
            d.sans_page(1).as_deref(),
            Some("pas de navigateur pour les télés sur cet appareil")
        );
        // Une image reçue : plus rien à dire.
        d.tabs.get_mut(&1).unwrap().recues = 1;
        assert_eq!(d.sans_page(1), None);
    }

    #[test]
    fn un_appui_met_la_mire_en_pause_et_la_relance() {
        let mut d = Displays::new();
        // (Pas de navigateur : la mire.)
        d.absent = true;
        d.tabs.insert(1, Tab::new(HOME_URL));
        let v = d.frame(1).unwrap().0;
        d.press(1, [0.5, 0.5]);
        d.update(0.1);
        let tab = &d.tabs[&1];
        assert!(tab.paused && d.frame(1).unwrap().0 > v);
        let t = tab.time;
        d.update(0.1);
        assert_eq!(d.tabs[&1].time, t, "le temps n'avance pas en pause");
        d.press(1, [0.2, 0.2]);
        d.update(0.1);
        assert!(!d.tabs[&1].paused && d.tabs[&1].time > t);
    }

    /// (v253) La file d'attente vient en entrant par le bord (v289 : **gauche**) sur sa
    /// zone, s'en va en regardant la page (il faut revenir par le bord), ou hors de portée
    /// (elle revient en se rapprochant). S'approcher en la visant déjà ne l'ouvre pas.
    #[test]
    fn le_volet_vient_du_bord_gauche_et_repart() {
        let mut p = Panneau::default();
        let z = [0.1, 0.4];
        // Le regard arrive de la gauche.
        assert!(!p.target(None, Some([-0.1, 0.4]), false, true, 0.016));
        assert!(p.target(Some(z), Some(z), false, true, 0.016));
        assert!(p.target(Some([0.2, 0.6]), Some([0.2, 0.6]), false, true, 0.016));
        // Hors de portée : fermé, mais il revient en se rapprochant.
        assert!(!p.target(None, Some(z), false, true, 0.016));
        assert!(p.target(Some(z), Some(z), false, true, 0.016));
        // Le regard va sur la page : fermé, et revenir sur la zone ne le rouvre pas.
        assert!(!p.target(Some([0.5, 0.4]), Some([0.5, 0.4]), false, true, 0.016));
        assert!(!p.target(Some(z), Some(z), false, true, 0.016));
        // Ressortir à gauche puis revenir : rouvert.
        assert!(!p.target(None, Some([-0.05, 0.4]), false, true, 0.016));
        assert!(p.target(Some(z), Some(z), false, true, 0.016));
        // Regard déjà sur l'écran, entrée par le haut, ou par la droite (l'ancien côté) : non.
        let mut p = Panneau::default();
        assert!(!p.target(None, Some(z), false, true, 0.016));
        assert!(!p.target(Some(z), Some(z), false, true, 0.016));
        let mut p = Panneau::default();
        p.target(None, Some([0.1, -0.1]), false, true, 0.016);
        assert!(!p.target(Some(z), Some(z), false, true, 0.016));
        let mut p = Panneau::default();
        p.target(None, Some([1.1, 0.4]), false, true, 0.016);
        assert!(!p.target(Some([0.9, 0.4]), Some([0.9, 0.4]), false, true, 0.016));
        // Par le bord gauche mais pour aller sur la page (pas dans la zone) : non plus.
        let mut p = Panneau::default();
        p.target(None, Some([-0.1, 0.4]), false, true, 0.016);
        assert!(!p.target(Some([0.4, 0.4]), Some([0.4, 0.4]), false, true, 0.016));
    }

    /// (v257) Avec la recherche ouverte à côté, regarder la vidéo ou ailleurs ne referme
    /// rien : seulement s'éloigner (tout revient en se rapprochant), ou fermer la recherche
    /// puis glisser sur la vidéo.
    #[test]
    fn avec_la_recherche_tout_l_ecran_garde_la_file() {
        let mut p = Panneau::default();
        let z = [0.1, 0.4];
        let v = [0.8, 0.5];
        p.target(None, Some([-0.1, 0.4]), false, true, 0.016);
        assert!(p.target(Some(z), Some(z), false, true, 0.016));
        // La recherche ouverte : la vidéo, ou ailleurs que l'écran, ne referment rien.
        assert!(p.target(Some(v), Some(v), true, true, 0.016), "la vidéo, à droite");
        assert!(p.target(None, Some([1.3, 0.5]), true, true, 0.016), "regard ailleurs");
        assert!(p.target(None, None, true, true, 0.016), "dos tourné");
        // S'éloigner : tout part ; se rapprocher : tout revient, même sans viser l'écran.
        assert!(!p.target(None, None, true, false, 0.016), "loin");
        assert!(p.target(None, None, true, true, 0.016), "revenu");
        // (v361) Parti 2 s : il se rouvre en revenant ; parti 4 s : plus (refaire le geste).
        for _ in 0..4 {
            assert!(!p.target(None, None, true, false, 0.5));
        }
        assert!(p.target(None, None, true, true, 0.016), "revenu après 2 s");
        for _ in 0..8 {
            assert!(!p.target(None, None, true, false, 0.5));
        }
        assert!(!p.target(None, None, true, true, 0.016), "rouvert après 4 s d'absence");
        p.target(None, Some([-0.1, 0.4]), true, true, 0.016);
        assert!(p.target(Some(z), Some(z), true, true, 0.016), "le geste du bord le rouvre");
        // On revient sur la file et on ferme la recherche : la file seule, que glisser sur
        // la vidéo referme.
        assert!(p.target(Some(z), Some(z), true, true, 0.016));
        assert!(p.target(Some(z), Some(z), false, true, 0.016));
        assert!(!p.target(Some(v), Some(v), false, true, 0.016));
        assert!(!p.target(Some(z), Some(z), false, true, 0.016), "il faut revenir par le bord");
    }

    /// Le regard entre par le bord gauche et reste sur le volet (`n` images de 16 ms).
    fn entre_par_la_gauche(t: &mut Tab, n: usize) {
        t.cursor = None;
        t.ray = Some([-0.05, 0.4]);
        t.pres = true;
        t.update(0.016);
        for _ in 0..n {
            t.cursor = Some([0.1, 0.4]);
            t.ray = t.cursor;
            t.update(0.016);
        }
    }

    /// (v439) « Vise 175 FPS au plus bas » : rien de collé sur la page (ni volet, ni recherche,
    /// ni veille), l'image de l'écran est la page elle-même, partagée sans copie, et chaque
    /// nouvelle image change la version ; le volet sorti, une image à part, et la page n'est
    /// jamais touchée ; en veille, l'image assombrie est à part aussi.
    #[test]
    fn l_ecran_montre_sa_page_sans_la_recopier() {
        let (w, h) = (PAGE_W as usize, PAGE_H as usize);
        let mut t = Tab::new(HOME_URL);
        t.page = Arc::new(vec![200u8; w * h * 4]);
        t.page_size = (w as u32, h as u32);
        t.loading = true;
        t.draw();
        let v0 = t.version;
        assert!(Arc::ptr_eq(&t.pixels, &t.page), "la page même, sans copie");
        assert_eq!(t.size, (w as u32, h as u32));
        t.page = Arc::new(vec![100u8; w * h * 4]);
        t.draw();
        assert!(Arc::ptr_eq(&t.pixels, &t.page));
        assert!(t.version > v0, "une nouvelle image, une nouvelle version");
        entre_par_la_gauche(&mut t, 30);
        let mut v = Volet::new(77);
        v.page = vec![9u8; VOLET_W as usize * h * 4];
        v.page_size = (VOLET_W, h as u32);
        t.volet = Some(v);
        t.draw();
        assert!(!Arc::ptr_eq(&t.pixels, &t.page), "le volet collé : une image à part");
        assert_eq!((t.pixels[0], t.pixels[(10 * w + 400) * 4]), (9, 100));
        assert!(t.page.iter().all(|b| *b == 100), "la page n'est pas touchée");
        // L'image d'avant tenue ailleurs (le rendu qui l'envoie) : elle ne change pas non plus.
        let tenue = t.pixels.clone();
        t.page = Arc::new(vec![50u8; w * h * 4]);
        t.draw();
        assert_eq!((tenue[0], tenue[(10 * w + 400) * 4]), (9, 100));
        assert_eq!((t.pixels[0], t.pixels[(10 * w + 400) * 4]), (9, 50));
        // En veille : sa dernière image, assombrie, à part.
        t.volet = None;
        t.o = 0.0;
        t.want_awake = false;
        t.draw();
        assert!(!Arc::ptr_eq(&t.pixels, &t.page));
        assert_eq!(t.pixels[0], 50 / 3);
        assert!(t.page.iter().all(|b| *b == 50));
    }

    /// (v289) Le volet vient sur **toutes les pages** (pas seulement le lecteur), glisse
    /// depuis la gauche, et la recherche sort à sa droite ; le jeu colle leurs images sur la
    /// page, et chaque clic va à qui est dessous.
    #[test]
    fn le_volet_glisse_sur_toutes_les_pages_et_prend_son_clic() {
        let (w, h) = (PAGE_W as usize, PAGE_H as usize);
        let mut t = Tab::new(HOME_URL);
        t.page = Arc::new(vec![200u8; w * h * 4]);
        t.page_size = (w as u32, h as u32);
        t.loading = true;
        entre_par_la_gauche(&mut t, 4);
        assert!(t.panel_open, "sur une page qui n'est pas le lecteur");
        assert!(t.o > 0.0 && t.o < 1.0, "il glisse : {}", t.o);
        entre_par_la_gauche(&mut t, 30);
        assert_eq!(t.o, 1.0);
        let mut v = Volet::new(77);
        v.page = vec![9u8; VOLET_W as usize * h * 4];
        v.page_size = (VOLET_W, h as u32);
        t.volet = Some(v);
        t.draw();
        let at = |t: &Tab, x: usize, y: usize| t.pixels[(y * w + x) * 4];
        assert_eq!(at(&t, 0, 10), 9, "le volet, collé contre le bord gauche");
        assert_eq!(at(&t, 351, 700), 9);
        assert_eq!(at(&t, 352, 10), 200, "la page, à sa droite");
        assert_eq!(t.cible([0.1, 0.5]), (Cible::Volet, (128, 360)));
        assert_eq!(t.cible([0.5, 0.5]).0, Cible::Page);
        // La recherche ouverte sort de sous le volet, vers la droite.
        let mut c = Cote::new(78, "yt", RECHERCHE_VIDEO);
        c.page = vec![5u8; COTE_W as usize * h * 4];
        c.page_size = (COTE_W, h as u32);
        t.cote = Some(c);
        for _ in 0..30 {
            t.cursor = Some([0.1, 0.4]);
            t.ray = t.cursor;
            t.update(0.016);
        }
        assert_eq!(t.s, 1.0);
        assert_eq!(at(&t, 352, 10), 5, "la recherche, à droite du volet");
        assert_eq!(at(&t, 815, 10), 5);
        assert_eq!(at(&t, 816, 10), 200);
        let x = 400.0 / PAGE_W as f32;
        assert_eq!(t.cible([x, 0.5]), (Cible::Cote, (48, 360)));
        // Hors de portée : tout rentre vers la gauche, d'un bloc.
        t.pres = false;
        t.cursor = None;
        for _ in 0..6 {
            t.update(0.016);
        }
        let (r, b, _) = t.bloc().unwrap();
        assert!(r < b && r > 0.0, "à mi-chemin : {r} / {b}");
        assert_eq!(at(&t, (r - 1.0) as usize, 10), 5, "la droite de la recherche sort en dernier");
        assert_eq!(at(&t, r as usize + 2, 10), 200);
        for _ in 0..30 {
            t.update(0.016);
        }
        assert_eq!(t.o, 0.0);
        assert!(t.bloc().is_none());
        assert_eq!(at(&t, 10, 10), 200, "rentré : la page entière");
        assert_eq!(t.cible([0.1, 0.5]).0, Cible::Page);
    }

    /// (v293) Un Short ne passe pas sous le volet : sa page se met en page plus étroite (la
    /// place du volet, et de la recherche ouverte) et le jeu la décale à droite du volet ; le
    /// clic suit. (v294) Toute page pareil, sauf le lecteur (il se décale lui-même).
    #[test]
    fn un_short_se_range_a_droite_du_volet() {
        let (w, h) = (PAGE_W as usize, PAGE_H as usize);
        let mut t = Tab::new(&crate::watch::short_url("dQw4w9WgXcQ"));
        t.addr = t.url.clone();
        t.loading = true;
        // Chaque colonne de la page porte son numéro (sur 8 bits).
        t.page = Arc::new((0..w * h).flat_map(|i| [(i % w) as u8, ((i % w) >> 8) as u8, 0, 255]).collect());
        t.page_size = (w as u32, h as u32);
        assert_eq!(t.largeur_voulue(), PAGE_W);
        entre_par_la_gauche(&mut t, 40);
        assert_eq!(t.largeur_voulue(), PAGE_W - VOLET_W);
        t.largeur = t.largeur_voulue();
        t.draw();
        let col = |t: &Tab, x: usize| {
            let i = (10 * w + x) * 4;
            t.pixels[i] as usize | (t.pixels[i + 1] as usize) << 8
        };
        assert_eq!(col(&t, 352), 0, "la page commence à droite du volet");
        assert_eq!(col(&t, 1279), 927);
        assert_eq!(t.cible([0.5, 0.5]), (Cible::Page, (640 - 352, 360)));
        // La recherche ouverte : encore plus étroit.
        t.cote = Some(Cote::new(5, "yt", RECHERCHE_VIDEO));
        assert_eq!(t.largeur_voulue(), PAGE_W - VOLET_W - COTE_W);
        // (v294) Toute autre page aussi (Twitch, Google…) ; le lecteur se décale lui-même.
        for url in [TWITCH.to_string(), RECHERCHE.to_string()] {
            let mut g = Tab::new(&url);
            g.addr = url;
            g.panel_open = true;
            assert_eq!(g.largeur_voulue(), PAGE_W - VOLET_W);
        }
        let mut l = Tab::new(&crate::watch::watch_url("vm:76979871", 0.0));
        l.addr = l.url.clone();
        l.panel_open = true;
        assert_eq!(l.largeur_voulue(), PAGE_W);
        // (v354) Une vidéo de YouTube est sur son site : elle se range à côté, elle aussi.
        let mut y = Tab::new(&crate::watch::watch_url("dQw4w9WgXcQ", 0.0));
        y.addr = y.url.clone();
        y.panel_open = true;
        assert_eq!(y.largeur_voulue(), PAGE_W - VOLET_W);
        // Volet parti : toute la largeur.
        t.cote = None;
        t.pres = false;
        t.cursor = None;
        for _ in 0..40 {
            t.update(0.016);
        }
        assert_eq!(t.largeur_voulue(), PAGE_W);
    }

    /// (v289) Le collage suit l'échelle des images (page ou onglet plus petits) et met du
    /// sombre là où l'onglet n'a pas d'image.
    #[test]
    fn le_collage_suit_l_echelle_et_le_sombre_comble() {
        let (w, h) = (64usize, 36usize);
        let mut dst = vec![0u8; w * h * 4];
        // Un onglet de 352 px de page, en image de 176 × 360 (moitié).
        let src: Vec<u8> = (0..176 * 360).flat_map(|i| [(i % 176) as u8, 0, 0, 255]).collect();
        colle(&mut dst, w, h, 0.0, 0.0, 352.0, &src, 176, 360);
        // 352 px de page sur 1280 = 17,6 colonnes de 64.
        assert_eq!(dst[0], 5, "colonne 0 : 10 px de page, pixel 5 de l'onglet");
        assert_eq!(dst[(5 * w + 10) * 4], ((10.5 * 20.0) / 2.0) as u8);
        assert_eq!(dst[(5 * w + 20) * 4 + 3], 0, "au-delà du volet : rien de touché");
        // Sa gauche hors de l'écran : on en voit la droite.
        let mut dst = vec![0u8; w * h * 4];
        colle(&mut dst, w, h, -100.0, 0.0, 252.0, &src, 176, 360);
        assert_eq!(dst[0], ((0.5 * 20.0 + 100.0) / 2.0) as u8);
        // Sans image : sombre.
        let mut dst = vec![0u8; w * h * 4];
        colle(&mut dst, w, h, 0.0, 0.0, 352.0, &[], 0, 0);
        assert_eq!(&dst[..4], &[15, 15, 15, 255]);
    }

    /// (v257) Un bouton de la file ouvre la recherche à côté (un onglet à elle) ; un clic et
    /// le clavier y vont quand le curseur est dessus ; « Fermer la recherche » la fait
    /// rentrer puis ferme son onglet. (v289) Le volet prend ses clics, et ses boutons du
    /// haut (Google, retour, suivant) sont des ordres à lui.
    #[test]
    fn la_recherche_a_cote_s_ouvre_prend_le_clic_et_se_ferme() {
        let mut d = Displays::new();
        let url = crate::watch::watch_url("dQw4w9WgXcQ", 0.0);
        let mut t = Tab::new(&url);
        t.addr = url;
        d.tabs.insert(1, t);
        d.recherche(1, Some("yt"));
        let bid = d.tabs[&1].cote.as_ref().unwrap().bid;
        assert_ne!(bid, 1);
        let vbid = d.bid_libre(1, VOLET_BID);
        assert!(vbid != 1 && vbid != bid);
        let t = d.tabs.get_mut(&1).unwrap();
        (t.o, t.s) = (1.0, 1.0);
        t.cote.as_mut().unwrap().opened = true;
        let mut v = Volet::new(vbid);
        v.opened = true;
        t.volet = Some(v);
        // Clic sur la recherche (à droite du volet) : à elle, qui peut prendre le clavier.
        d.press(1, [0.5, 0.5]);
        let t = &d.tabs[&1];
        assert!(t.appui == Cible::Cote && t.cote.as_ref().unwrap().typing_ok > 0.0 && t.typing_ok == 0.0);
        d.tabs.get_mut(&1).unwrap().cote.as_mut().unwrap().editing = true;
        assert_eq!(d.clavier(1), bid, "le clavier va à la recherche");
        d.key(1, "enter");
        let c = d.tabs[&1].cote.as_ref().unwrap();
        assert!(!c.editing && c.blur_in.is_some());
        assert_eq!(d.clavier(1), 1);
        // Clic sur le volet : à lui ; la recherche perd son champ.
        d.tabs.get_mut(&1).unwrap().cote.as_mut().unwrap().editing = true;
        d.press(1, [0.1, 0.5]);
        let t = &d.tabs[&1];
        assert!(t.appui == Cible::Volet && !t.cote.as_ref().unwrap().editing && t.typing_ok == 0.0);
        assert_eq!(d.clavier(1), 1);
        // Clic sur la vidéo (à droite) : à la page.
        d.press(1, [0.9, 0.5]);
        assert!(d.tabs[&1].appui == Cible::Page && d.tabs[&1].typing_ok > 0.0);
        assert_eq!(d.clavier(1), 1);
        // (v353) Le bouton d'un site la ramène toujours à sa page d'accueil, même si elle y
        // était déjà (« tu recharges YouTube »).
        d.tabs.get_mut(&1).unwrap().cote.as_mut().unwrap().url = "https://www.youtube.com/results?search_query=x".into();
        d.recherche(1, Some("yt"));
        let c = d.tabs[&1].cote.as_ref().unwrap();
        assert_eq!((c.url.as_str(), c.change.as_deref()), (RECHERCHE_VIDEO, Some(RECHERCHE_VIDEO)));
        // Fermée : elle rentre, puis son onglet est fermé ; rouverte sur la page d'accueil.
        d.tabs.get_mut(&1).unwrap().cote.as_mut().unwrap().url = "https://www.youtube.com/results?search_query=x".into();
        d.recherche(1, None);
        d.update(0.2);
        assert!(d.tabs[&1].cote.is_some());
        d.update(COTE_FERME_S);
        assert!(d.tabs[&1].cote.is_none());
        d.recherche(1, Some("yt"));
        assert_eq!(d.tabs[&1].cote.as_ref().unwrap().url, RECHERCHE_VIDEO);
        assert_eq!(ordre_recherche(r#"{"recherche":true}"#), Some(Some("yt")));
        assert_eq!(ordre_recherche(r#"{"recherche":"dm"}"#), Some(Some("dm")));
        assert_eq!(ordre_recherche(r#"{"recherche":false}"#), Some(None));
        assert_eq!(ordre_recherche(r#"{"clic":"dQw4w9WgXcQ"}"#), None);
        assert_eq!(ordre_nav(r#"{"nav":"google"}"#), Some(Nav::Google));
        assert_eq!(ordre_nav(r#"{"nav":"twitch"}"#), Some(Nav::Twitch));
        assert_eq!(ordre_nav(r#"{"nav":"retour"}"#), Some(Nav::Retour));
        assert_eq!(ordre_nav(r#"{"nav":"suivant"}"#), Some(Nav::Suivant));
        assert_eq!(ordre_nav(r#"{"nav":"ailleurs"}"#), None);
        assert_eq!(ordre_nav(r#"{"retire":0,"v":"dQw4w9WgXcQ"}"#), None);
        assert_eq!(page_panel(r#"{"o":true,"r":true}"#), Some((true, "yt")));
        assert_eq!(page_panel(r#"{"o":true,"r":"vm"}"#), Some((true, "vm")));
        assert_eq!(page_panel(r#"{"o":true}"#), Some((true, "")));
    }

    /// (v354) Une vidéo de YouTube sur son site se met en plein écran (touche F) : on
    /// reconnaît la page et son état de plein écran.
    #[test]
    fn plein_ecran_des_videos_de_youtube() {
        let x = "dQw4w9WgXcQ";
        assert_eq!(video_youtube_du_site(&format!("https://www.youtube.com/watch?v={x}&t=5s")).as_deref(), Some(x));
        assert_eq!(video_youtube_du_site(&format!("https://www.youtube.com/shorts/{x}")), None);
        assert_eq!(video_youtube_du_site(&crate::watch::watch_url("vm:1", 0.0)), None);
        assert_eq!(video_youtube_du_site("https://www.youtube.com/"), None);
        assert!(page_plein_ecran(r#"{"u":"x","t":1,"p":false,"fs":true}"#));
        assert!(!page_plein_ecran(r#"{"u":"x","t":1,"p":false}"#));
    }

    /// (v391) Jusqu'au plein écran : un essai dès que la vidéo joue (pas pendant une pub), un
    /// autre `PLEIN_ATTENTE_S` plus tard si la page n'est pas en plein écran, au plus
    /// `PLEIN_ESSAIS` ; plus rien une fois en plein écran (le joueur peut en sortir) ; tout
    /// recommence pour une autre vidéo, ou quand le jeu relance la page (`open`). (v397) Chaque
    /// essai est un double clic sur le lecteur ; pendant `PLEIN_MUET_S`, les états de la page
    /// ne vont pas à regarder ensemble.
    #[test]
    fn en_plein_ecran_la_recherche_reste_comme_le_joueur_la_veut() {
        // (v401) La recherche à côté ouverte (pour la file) : elle reste ouverte et s'ouvre,
        // plein écran ou non (la v400 la rentrait : elle ne s'ouvrait plus correctement).
        let mut y = Tab::new(&crate::watch::watch_url("dQw4w9WgXcQ", 0.0));
        y.addr = y.url.clone();
        y.panel_open = true;
        y.cote = Some(Cote::new(5, "yt", RECHERCHE_VIDEO));
        y.page_fs = true;
        assert_eq!(y.largeur_voulue(), PAGE_W - VOLET_W - COTE_W);
        // Le joueur l'a ouverte (volet armé depuis le bord) et vise ailleurs sur l'écran.
        y.panneau.armed = true;
        y.pres = true;
        y.cursor = Some([0.5, 0.5]);
        y.ray = Some([0.5, 0.5]);
        for _ in 0..60 {
            y.update(0.016);
        }
        assert!(y.panel_open, "elle tient le volet ouvert tant que le joueur est là");
        assert!(y.s > 0.99, "sortie");
    }

    #[test]
    fn une_video_qui_joue_sans_image_fait_recreer_la_capture() {
        // (v400) Aucune image du navigateur depuis `RECAPTURE_S` alors que la vidéo joue : la
        // capture est redemandée, puis pas avant `RECAPTURE_ENCORE_S`.
        let mut d = Displays::new();
        let mut t = Tab::new(&crate::watch::watch_url("dQw4w9WgXcQ", 0.0));
        t.opened = true;
        t.playing = true;
        d.tabs.insert(1, t);
        d.update(RECAPTURE_S - 0.5);
        assert_eq!(d.tabs[&1].recapture_dans, 0.0, "pas encore");
        d.update(1.0);
        assert_eq!(d.tabs[&1].recapture_dans, RECAPTURE_ENCORE_S);
        d.update(1.0);
        assert!(d.tabs[&1].recapture_dans < RECAPTURE_ENCORE_S, "pas redemandée tout de suite");
        // En pause (rien ne bouge, aucune image n'est attendue) : rien.
        let mut d = Displays::new();
        let mut t = Tab::new(&crate::watch::watch_url("dQw4w9WgXcQ", 0.0));
        t.opened = true;
        t.playing = false;
        d.tabs.insert(1, t);
        d.update(RECAPTURE_S * 3.0);
        assert_eq!(d.tabs[&1].recapture_dans, 0.0);
    }

    #[test]
    fn le_double_clic_jusqu_au_plein_ecran() {
        let (x, y) = ("dQw4w9WgXcQ", "aaaaaaaaaaa");
        let mut p = Plein::default();
        assert_eq!(p.etat(x, true, true, false, false), PleinAct::Rien, "pendant la pub");
        // (v401) Pas à l'instant où la vidéo démarre : YouTube n'y suivait pas le navigateur.
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Rien, "elle vient de démarrer");
        p.passe(PLEIN_APRES_S);
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Appui(1));
        assert!(p.muet > 0.0, "la pause du double clic irait aux autres");
        p.passe(PLEIN_MUET_S);
        assert_eq!(p.muet, 0.0);
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Rien, "le temps de voir si ça a pris");
        p.passe(PLEIN_ATTENTE_S);
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Appui(2));
        // (v401) La page en plein écran sans le lecteur de YouTube : pas réussi, coincée ; elle
        // en sort (une fois), puis le vrai plein écran.
        assert_eq!(p.etat(x, true, false, true, false), PleinAct::Rien);
        assert!(!p.a_defaire(), "le temps que YouTube suive");
        p.passe(PLEIN_COINCE_S);
        assert!(p.a_defaire(), "coincée : elle sort du plein écran");
        assert!(!p.a_defaire(), "une fois");
        assert_eq!(p.etat(x, true, false, true, true), PleinAct::Fait(2));
        p.passe(10.0);
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Rien, "le joueur en est sorti");
        // Coincée après coup aussi (le défilement et le bouton du joueur ne marchaient plus).
        assert_eq!(p.etat(x, true, false, true, false), PleinAct::Rien);
        p.passe(PLEIN_COINCE_S);
        assert!(p.a_defaire());
        // Une autre vidéo : on recommence (rien en pause) ; au bout des essais, abandon.
        assert_eq!(p.etat(y, false, false, false, false), PleinAct::Rien);
        assert_eq!(p.etat(y, true, false, false, false), PleinAct::Rien);
        p.passe(PLEIN_APRES_S / 2.0);
        assert_eq!(p.etat(y, false, false, false, false), PleinAct::Rien, "en pause");
        p.passe(PLEIN_APRES_S / 2.0);
        assert_eq!(p.etat(y, true, false, false, false), PleinAct::Rien, "la pause remet à zéro");
        p.passe(PLEIN_APRES_S);
        assert_eq!(p.etat(y, true, false, false, false), PleinAct::Appui(1));
        for n in 2..=PLEIN_ESSAIS {
            p.passe(PLEIN_ATTENTE_S);
            assert_eq!(p.etat(y, true, false, false, false), PleinAct::Appui(n));
        }
        p.passe(PLEIN_ATTENTE_S);
        assert_eq!(p.etat(y, true, false, false, false), PleinAct::Abandon);
        p.passe(PLEIN_ATTENTE_S);
        assert_eq!(p.etat(y, true, false, false, false), PleinAct::Rien);
        // Déjà en plein écran (la page l'était) : aucun essai.
        let mut p = Plein::default();
        assert_eq!(p.etat(x, true, false, true, true), PleinAct::Fait(0));
        // Le jeu relance la même vidéo : de nouveau en plein écran.
        let mut d = Displays::new();
        let url = crate::watch::watch_url(x, 0.0);
        let mut t = Tab::new(&url);
        assert_eq!(t.plein.etat(x, true, false, true, true), PleinAct::Fait(0));
        d.tabs.insert(1, t);
        d.open(1, &url);
        let p = &mut d.tabs.get_mut(&1).unwrap().plein;
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Rien);
        p.passe(PLEIN_APRES_S);
        assert_eq!(p.etat(x, true, false, false, false), PleinAct::Appui(1));
        // (v401) L'état de la page dit si le lecteur de YouTube est en plein écran.
        assert!(page_plein_youtube(r#"{"fs":true,"fy":true}"#));
        assert!(!page_plein_youtube(r#"{"fs":true,"fy":false}"#));
        assert!(page_plein_youtube(r#"{"fs":true}"#), "autre page : comme la page");
        assert!(
            crate::edge::scripts::PAGE_JS.contains("fy:!!(mp&&mp.classList&&mp.classList.contains('ytp-fullscreen'))"),
            "le script d'état le dit"
        );
        // Le secours tient sur une ligne, relance la vidéo restée en pause, ne dit réussi que le
        // lecteur de YouTube en plein écran, défait une page coincée, ne clique le bouton que
        // hors plein écran, dit la sortie du plein écran, et le reste au journal.
        let js = PLEIN_SECOURS_JS;
        assert!(!js.contains('\n') && js.starts_with("(()=>{") && js.ends_with("})()"), "{js}");
        assert!(js.contains("if(window.__mlb_jouait&&v&&v.paused&&!v.ended){v.play();"));
        assert!(js.contains("classList.contains('ytp-fullscreen')"));
        assert!(js.contains("if(Y()){D('oui (double clic)');return;}"));
        assert!(js.contains("if(document.fullscreenElement){D('page en plein écran, mais pas le lecteur de YouTube : coincée, défaite');document.exitFullscreen()"));
        assert!(js.contains(".ytp-fullscreen-button") && js.contains("__minelib_diag__"));
        assert!(js.contains("'fullscreenchange'") && js.contains("D('sorti après '"));
        assert!(PLEIN_DEFAIRE_JS.contains("document.exitFullscreen()"));
        // Le navigateur double-clique là où la page dit que le lecteur est.
        let l = crate::edge::scripts::LECTEUR_JS;
        assert!(!l.contains('\n') && l.contains("#movie_player") && l.contains("window.__mlb_jouait="));
        assert_eq!(crate::edge::scripts::centre_du_lecteur("[427,307]"), Some((427, 307)));
        assert_eq!(crate::edge::scripts::centre_du_lecteur("null"), None);
        assert_eq!(crate::edge::scripts::centre_du_lecteur("[0,307]"), None);
        assert_eq!(crate::edge::scripts::centre_du_lecteur("\"427,307\""), None);
    }

    /// (v353) Les flèches et Entrée sur un écran visé : le volume de l'écran (pour soi, par
    /// pas de 5 %, entre 0 et 100 %), reculer ou avancer, la pause ; seulement sur une page qui
    /// montre une vidéo. Les scripts tiennent sur une ligne et passent par les lecteurs.
    #[test]
    fn fleches_et_entree_sur_la_video_d_un_ecran() {
        let mut d = Displays::new();
        let url = crate::watch::watch_url("dQw4w9WgXcQ", 0.0);
        let mut t = Tab::new(&url);
        t.addr = url;
        t.opened = true;
        d.tabs.insert(1, t);
        let mut g = Tab::new("https://www.google.com/");
        g.opened = true;
        d.tabs.insert(2, g);
        assert!(d.montre_video(1) && !d.montre_video(2) && !d.montre_video(3));
        assert_eq!(d.change_volume(1, -0.05), 0.95);
        for _ in 0..30 {
            d.change_volume(1, -0.05);
        }
        assert_eq!(d.change_volume(1, 0.0), 0.0);
        assert_eq!(d.change_volume(1, 0.051), 0.05);
        for _ in 0..30 {
            d.change_volume(1, 0.05);
        }
        assert_eq!(d.change_volume(1, 0.0), 1.0);
        for js in [seek_by_js(-5.0), volume_js(0.4), TOGGLE_JS.to_string(), PAUSE_JS.to_string()] {
            assert!(!js.contains('\n'), "{js}");
            assert!(js.starts_with("(()=>{") && js.ends_with("})()"), "{js}");
        }
        let js = seek_by_js(-5.0);
        assert!(js.contains("const d=-5.0;") && js.contains("p.seekTo(Math.max(0,t),true)"));
        assert!(js.contains("t=Math.min(t,du-0.5)"), "jamais au-delà de la fin");
        let js = volume_js(0.4);
        assert!(js.contains("p.setVolume(40)") && js.contains("m.volume=w") && js.contains("x.setVolume(w)"));
        assert!(TOGGLE_JS.contains("getPlayerState") && TOGGLE_JS.contains("playerIsPlaying"));
        // (v353) Le menu en ligne coupe le son de tous les écrans chez soi, puis le rend.
        d.couper_son(true);
        assert!(d.muet);
        d.set_volume(0.8);
        d.couper_son(false);
        assert!(!d.muet && (d.volume - 0.8).abs() < 1e-6);
    }

    /// (v444) « Le volume que j'ai changé avec les flèches sur une télé doit être conservé même si
    /// je déco-reco ; ce changement se fait par télés d'un joueur : si je change le son de la télé
    /// d'Omar, toutes ses télés sont à x % ; si je change celle d'Ali, toutes ses télés sont à x %,
    /// et c'est conservé pour moi » (Viendax, 5 décembre).
    #[test]
    fn le_volume_des_fleches_est_celui_des_teles_du_proprietaire_et_reste() {
        let dir = std::env::temp_dir().join(format!("minelib-teles-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let fichier = dir.join("fox.teles");
        let _ = std::fs::remove_file(&fichier);
        let ouvert = |url: &str| {
            let mut t = Tab::new(url);
            t.addr = url.to_string();
            t.opened = true;
            t
        };
        let url = crate::watch::watch_url("dQw4w9WgXcQ", 0.0);
        let mut d = Displays::new();
        d.charge_volumes(fichier.clone());
        for id in 1..=4 {
            d.tabs.insert(id, ouvert(&url));
        }
        d.set_owners(&[(1, "Omar".into()), (2, "omar".into()), (3, "Ali".into()), (4, "fox".into())]);
        assert_eq!(d.change_volume(1, -0.25), 0.75);
        let vol = |d: &Displays, id: u32| d.tabs[&id].vol;
        assert_eq!((vol(&d, 1), vol(&d, 2), vol(&d, 3), vol(&d, 4)), (0.75, 0.75, 1.0, 1.0), "toutes les télés d'Omar");
        assert_eq!(d.change_volume(3, -0.5), 0.5);
        assert_eq!((vol(&d, 1), vol(&d, 2), vol(&d, 3), vol(&d, 4)), (0.75, 0.75, 0.5, 1.0), "celles d'Ali à part");
        // Gardé : écrit peu après le dernier changement, pas à chaque pas.
        d.avance_volumes(0.1);
        assert!(!fichier.exists(), "pas encore");
        d.avance_volumes(VOLUMES_ECRITS_APRES_S);
        let texte = std::fs::read_to_string(&fichier).unwrap();
        assert!(texte.contains("omar=75\n") && texte.contains("ali=50\n") && !texte.contains("fox="), "{texte}");
        // Déconnexion, reconnexion : une autre partie relit le fichier ; une télé d'Omar qui
        // s'ouvre ensuite a son volume.
        drop(d);
        let mut d = Displays::new();
        d.charge_volumes(fichier.clone());
        d.tabs.insert(7, Tab::new(HOME_URL));
        d.tabs.insert(8, ouvert(&url));
        d.set_owners(&[(7, "OMAR".into()), (8, "ali".into())]);
        assert_eq!((vol(&d, 7), vol(&d, 8)), (0.75, 0.5));
        assert!(d.tabs[&7].vol_pour.is_empty(), "donné à sa page quand elle s'ouvrira");
        // Une télé dont on ne connaît pas encore le propriétaire : pour elle seule, rien de gardé.
        d.tabs.insert(9, ouvert(&url));
        assert_eq!(d.change_volume(9, -0.1), 0.9);
        assert_eq!((vol(&d, 7), vol(&d, 8), vol(&d, 9)), (0.75, 0.5, 0.9));
        assert!(d.volumes_a_ecrire.is_none());
        drop(d);
        let _ = std::fs::remove_dir_all(&dir);
        // Le fichier est lu sans confiance : lignes inconnues ignorées, valeurs bornées.
        let v = lire_volumes("# titre\nomar=40\nx=abc\nsans egal\ny=150\nz=-5\n=30\nAli = 33\n");
        assert_eq!(v.len(), 4, "{v:?}");
        assert_eq!((v["omar"], v["y"], v["z"], v["ali"]), (0.4, 1.0, 0.0, 0.35));
        // Un fichier par compte, à côté de ses autres fichiers ; rien hors du dossier.
        assert!(fichier_des_volumes("Fox").ends_with(std::path::Path::new("comptes").join("fox.teles")));
        assert!(fichier_des_volumes("").ends_with("solo.teles"));
        assert!(fichier_des_volumes("../x").ends_with(std::path::Path::new("comptes").join("___x.teles")));
    }

    /// (v458) « Foxy avait déjà lancé une vidéo YouTube quand j'ai rejoint et ça m'a chargé la
    /// page d'accueil au lieu de la vidéo où elle en était » (Viendax, 6 décembre). En ligne, à
    /// l'arrivée, une page neuve attend la vidéo partagée au lieu d'ouvrir l'accueil : elle
    /// s'ouvre dessus dès qu'elle arrive, sur l'accueil au bout de l'attente sinon.
    #[test]
    fn a_l_arrivee_une_page_attend_la_video_partagee() {
        let mut d = Displays::new();
        d.browser = Some(Browser {
            child: None,
            stdin: None,
            inbox: Default::default(),
            started: std::time::Instant::now(),
        });
        d.attends_la_video(ATTENTE_VIDEO_S);
        d.sync(&[1, 2]);
        assert!(d.tabs.values().all(|t| t.want_awake));
        d.apply();
        assert!(!d.tabs[&1].opened && !d.tabs[&2].opened, "aucun accueil pendant l'attente");
        // La vidéo partagée de l'écran 1 arrive : sa page s'ouvre dessus, directement.
        let url = crate::watch::watch_url("dQw4w9WgXcQ", 204.0);
        d.open(1, &url);
        d.avance_attente(1.0);
        d.apply();
        assert!(d.tabs[&1].opened && d.tabs[&1].url == url);
        assert!(!d.tabs[&2].opened);
        // Rien pour l'écran 2 : l'accueil au bout de l'attente.
        d.avance_attente(ATTENTE_VIDEO_S - 1.5);
        d.apply();
        assert!(!d.tabs[&2].opened);
        d.avance_attente(1.0);
        d.apply();
        assert!(d.tabs[&2].opened && d.tabs[&2].url == HOME_URL);
        // Ensuite (un écran posé plus tard, ou hors ligne : jamais d'attente), tout de suite.
        d.sync(&[1, 2, 3]);
        d.apply();
        assert!(d.tabs[&3].opened);
        let mut solo = Displays::new();
        solo.browser = Some(Browser {
            child: None,
            stdin: None,
            inbox: Default::default(),
            started: std::time::Instant::now(),
        });
        solo.sync(&[7]);
        solo.apply();
        assert!(solo.tabs[&7].opened && solo.tabs[&7].url == HOME_URL);
    }

    /// (v289) Le volet est créé la première fois qu'on le fait venir, et reçoit ce qu'il
    /// doit montrer : la file (numéros vérifiés), l'historique, la recherche, en ligne.
    #[test]
    fn le_volet_se_cree_et_recoit_son_etat() {
        let mut d = Displays::new();
        d.tabs.insert(4, Tab::new(HOME_URL));
        d.tabs.insert(5, Tab::new(HOME_URL));
        let lus = vec!["dQw4w9WgXcQ".to_string()];
        let file = vec!["<script>".to_string(), "dm:x8abcd".to_string()];
        d.set_files(true, |id| {
            (id == 4).then_some(crate::watch::Liste {
                lus: &lus[..],
                id: "vm:123456",
                queue: &file[..],
                pause: true,
                fini: false,
            })
        });
        assert_eq!(d.tabs[&4].file.len(), 4);
        assert_eq!(d.tabs[&4].pos, Some(1));
        assert!(d.tabs[&5].file.is_empty() && d.tabs[&5].pos.is_none());
        d.tabs.get_mut(&4).unwrap().panel_open = true;
        d.update(0.016);
        let t = &d.tabs[&4];
        let v = t.volet.as_ref().expect("volet créé");
        assert_ne!(v.bid, 4);
        let mut t = Tab::new(HOME_URL);
        t.file = d.tabs[&4].file.clone();
        t.pos = Some(1);
        t.pause = d.tabs[&4].pause;
        t.en_ligne = true;
        t.history = 1;
        let e: serde_json::Value = serde_json::from_str(&etat_volet(&t)).unwrap();
        assert_eq!(e["f"], serde_json::json!(["dQw4w9WgXcQ", "vm:123456", "", "dm:x8abcd"]));
        assert_eq!(e["c"], 1);
        assert_eq!(e["p"], true);
        assert_eq!(e["i"], false, "la page n'est pas sur elle");
        t.addr = crate::watch::watch_url("vm:123456", 30.0);
        let e: serde_json::Value = serde_json::from_str(&etat_volet(&t)).unwrap();
        assert_eq!(e["i"], true);
        assert_eq!(e["h"], 1);
        assert_eq!(e["r"], "");
        assert_eq!(e["l"], true);
        // (v492) En plein écran : le volet montre le tchat et la sortie.
        assert_eq!(e["t"], false);
        t.grand = true;
        let e: serde_json::Value = serde_json::from_str(&etat_volet(&t)).unwrap();
        assert_eq!(e["t"], true);
        assert_eq!(ordre_jeu(r#"{"jeu":"tchat"}"#), Some(Jeu::Tchat));
        assert_eq!(ordre_jeu(r#"{"jeu":"sortir"}"#), Some(Jeu::Sortir));
        assert_eq!(ordre_jeu(r#"{"jeu":"autre"}"#), None);
        assert_eq!(ordre_jeu(r#"{"nav":"google"}"#), None);
        let html = crate::edge::scripts::VOLET_HTML;
        assert!(
            html.contains("$('jeu').hidden=e.t!==true;"),
            "la rangée du jeu hors du plein écran"
        );
        assert!(html.contains("ordre({jeu:'tchat'})") && html.contains("ordre({jeu:'sortir'})"));
        assert!(
            html.find("id=\"jeu\"").unwrap() < html.find("id=\"nav\"").unwrap(),
            "le tchat est tout en haut du volet"
        );
        t.cote = Some(Cote::new(5, "vm", RECHERCHE_VIDEO));
        let e: serde_json::Value = serde_json::from_str(&etat_volet(&t)).unwrap();
        assert_eq!(e["r"], "vm");
    }

    /// (v441) « Je dois pouvoir supprimer la vidéo en cours de lecture quoi qu'il arrive par la
    /// playlist » : plus rien en cours (la vidéo en cours retirée sans suivante), le volet ne
    /// montre que les vues, et le rang de celle en cours est juste après elles (la longueur de
    /// la playlist) ; le × de la vidéo en cours n'y est plus jamais caché.
    #[test]
    fn le_volet_montre_une_playlist_sans_video_en_cours() {
        let mut d = Displays::new();
        d.tabs.insert(4, Tab::new(HOME_URL));
        let lus = vec!["dQw4w9WgXcQ".to_string(), "dm:x8abcd".to_string()];
        let liste =
            |id: &'static str| crate::watch::Liste { lus: &lus[..], id, queue: &[], pause: true, fini: false };
        d.set_files(true, |_| Some(liste("")));
        assert_eq!((d.tabs[&4].file.clone(), d.tabs[&4].pos), (lus.clone(), Some(2)));
        let e: serde_json::Value = serde_json::from_str(&etat_volet(&d.tabs[&4])).unwrap();
        assert_eq!(e["f"], serde_json::json!(["dQw4w9WgXcQ", "dm:x8abcd"]));
        assert_eq!((e["c"].as_i64(), e["i"].as_bool()), (Some(2), Some(false)));
        // Une vidéo de nouveau en cours : elle revient dans la playlist, à son rang.
        d.set_files(true, |_| Some(liste("vm:123456")));
        assert_eq!(d.tabs[&4].file.len(), 3);
        assert_eq!((d.tabs[&4].file[2].as_str(), d.tabs[&4].pos), ("vm:123456", Some(2)));
        d.set_files(true, |_| Some(liste("")));
        assert_eq!(d.tabs[&4].file, lus);
        // Le volet : le × de celle en cours toujours là, et un rang après la dernière permis.
        let html = crate::edge::scripts::VOLET_HTML;
        assert!(!html.contains(".v.cours .x{visibility:hidden}"), "× caché sur celle en cours");
        assert!(html.contains("e.c<=f.length?e.c:-1"), "rang après la dernière refusé");
        assert!(html.contains("'Retirer et arrêter la vidéo'"));
    }

    /// (v445) « Je ne dois pas pouvoir poser de bloc dans les blocs de place que prend la
    /// télé » : les cases qu'un écran posé traverse, sur un mur et debout sur un sol ; ni le
    /// bloc qui le porte, ni les cases qu'il ne fait que toucher.
    #[test]
    fn un_ecran_prend_les_cases_qu_il_traverse() {
        // Écran normal (4 × 2,25) sur la face +x du bloc (0, 64, 0) : la colonne x = 1, de
        // y = 64 à 66 (son haut est à 66,25), de z = −2 à 2 (−1,5 à 2,5).
        let mur = Placed::new([0, 64, 0], [1, 0, 0], Vec3::new(5.0, 65.0, 0.5), NORMAL);
        let pris: Vec<[i32; 3]> = (-3..=3)
            .flat_map(|x| (62..=68).flat_map(move |y| (-4..=4).map(move |z| [x, y, z])))
            .filter(|&p| mur.occupies(p))
            .collect();
        let voulu: Vec<[i32; 3]> =
            (64..=66).flat_map(|y| (-2..=2).map(move |z| [1, y, z])).collect();
        let mut pris_tries = pris.clone();
        pris_tries.sort_unstable();
        let mut voulu_tries = voulu.clone();
        voulu_tries.sort_unstable();
        assert_eq!(pris_tries, voulu_tries);
        assert!(!mur.occupies([0, 64, 0]), "le bloc qui le porte");
        // Debout sur le sol (bloc (0, 63, 0)), tourné vers z : la rangée z = 0, de x = −2 à 2,
        // de y = 64 à 66.
        let sol = Placed::new([0, 63, 0], [0, 1, 0], Vec3::new(0.5, 65.0, 6.0), NORMAL);
        assert_eq!(sol.facing, [0, 0, 1]);
        for p in [[0, 64, 0], [-2, 64, 0], [2, 66, 0]] {
            assert!(sol.occupies(p), "{p:?}");
        }
        for p in [[0, 63, 0], [0, 64, 1], [0, 64, -1], [0, 67, 0], [3, 64, 0]] {
            assert!(!sol.occupies(p), "{p:?}");
        }
    }

    /// (v243) Entrée rend le clavier au jeu tout de suite, et le champ perd le focus un
    /// instant après. Un champ qui prend le focus sans clic récent (la page qui le remet
    /// en chargeant) n'a pas le clavier.
    #[test]
    fn entree_rend_le_clavier_et_la_page_ne_le_reprend_pas_seule() {
        let mut d = Displays::new();
        d.tabs.insert(1, Tab::new(HOME_URL));
        d.press(1, [0.5, 0.1]);
        assert!(d.tabs[&1].typing_ok > 0.0, "un clic ouvre la fenêtre de saisie");
        d.tabs.get_mut(&1).unwrap().editing = true;
        d.key(1, "enter");
        let t = &d.tabs[&1];
        assert!(!t.editing && t.typing_ok == 0.0 && t.blur_in.is_some());
        d.update(BLUR_AFTER_ENTER + 0.01);
        assert!(d.tabs[&1].blur_in.is_none());
        // Longtemps après le clic, la fenêtre de saisie est fermée.
        d.press(1, [0.5, 0.1]);
        d.update(TYPING_AFTER_CLICK + 0.1);
        assert_eq!(d.tabs[&1].typing_ok, 0.0);
    }

    /// (v243) Une vidéo qui joue sur un écran en vue reste à 60 images/s même sans le
    /// viser, et une baisse n'est demandée qu'après `LOWER_AFTER`.
    #[test]
    fn une_video_qui_joue_garde_ses_60_images() {
        let mut d = Displays::new();
        for id in 1..=4 {
            d.tabs.insert(id, Tab::new(HOME_URL));
        }
        for id in [2, 3, 4] {
            d.tabs.get_mut(&id).unwrap().playing = true;
        }
        let seen: Vec<Seen> = (1..=4)
            .map(|id| Seen { id, dist: 5.0 + id as f32, visible: true })
            .collect();
        d.schedule(&seen, Some(1));
        let fps: Vec<i32> = (1..=4).map(|id| d.tabs[&id].want_fps).collect();
        // Le regardé, puis deux vidéos qui jouent ; la troisième redescend à 30.
        assert_eq!(fps, vec![FPS_LOOKED, FPS_LOOKED, FPS_LOOKED, FPS_NEAR]);
        // Une baisse voulue s'accumule avant d'être envoyée.
        let t = d.tabs.get_mut(&4).unwrap();
        t.fps_sent = FPS_LOOKED;
        d.update(0.5);
        d.update(0.5);
        assert!((d.tabs[&4].lower_for - 1.0).abs() < 1e-4);
        d.tabs.get_mut(&4).unwrap().want_fps = FPS_LOOKED;
        d.update(0.1);
        assert_eq!(d.tabs[&4].lower_for, 0.0);
    }

    /// (v398) « Peut-être que ça ne regarde pas assez régulièrement si ces couleurs ont
    /// changé » : un écran hors de vue que suivent des machines de soirée garde 10 images par
    /// seconde (2 avant), pour que leurs couleurs suivent sa vidéo ; sans machines, 2.
    #[test]
    fn un_ecran_suivi_par_des_machines_garde_des_images_hors_de_vue() {
        let mut d = Displays::new();
        for id in 1..=2 {
            d.tabs.insert(id, Tab::new(HOME_URL));
        }
        let seen: Vec<Seen> = (1..=2).map(|id| Seen { id, dist: 10.0, visible: false }).collect();
        d.follow(vec![2]);
        d.schedule(&seen, None);
        assert_eq!((d.tabs[&1].want_fps, d.tabs[&2].want_fps), (FPS_HIDDEN, FPS_FOLLOWED));
        d.follow(Vec::new());
        d.schedule(&seen, None);
        assert_eq!(d.tabs[&2].want_fps, FPS_HIDDEN);
        // Regardé, il garde ses 60.
        d.follow(vec![2]);
        d.schedule(&[Seen { id: 2, dist: 5.0, visible: true }], Some(2));
        assert_eq!(d.tabs[&2].want_fps, FPS_LOOKED);
        // L'image de sa page, sans ce que le jeu colle dessus, et où est sa vidéo.
        assert!(d.video_frame(2).is_none(), "pas encore d'image");
        let t = d.tabs.get_mut(&2).unwrap();
        t.page = Arc::new(vec![7u8; 16 * 9 * 4]);
        t.page_size = (16, 9);
        t.page_version = 3;
        t.video = page_video(r#"{"vr":[0,0.1,1,0.9],"fs":false}"#);
        let f = d.video_frame(2).unwrap();
        assert_eq!((f.version, f.size, f.pixels.len(), f.video), (3, (16, 9), 16 * 9 * 4, Some([0.0, 0.1, 1.0, 0.9])));
    }

    #[test]
    fn chaque_ecran_sa_page() {
        let mut d = Displays::new();
        d.tabs.insert(1, Tab::new(HOME_URL));
        d.tabs.insert(2, Tab::new(HOME_URL));
        d.press(1, [0.5, 0.5]);
        d.update(0.1);
        assert!(d.tabs[&1].paused && !d.tabs[&2].paused);
        // Le curseur n'est que sur l'écran visé.
        d.hover(Some((2, [0.3, 0.3])));
        assert!(d.tabs[&1].cursor.is_none() && d.tabs[&2].cursor.is_some());
    }

    #[test]
    fn numero_stable_et_distinct() {
        let a = wall();
        assert_eq!(a.id(), Placed::new([0, 1, 0], [0, 0, 1], Vec3::ZERO, NORMAL).id());
        assert_ne!(a.id(), Placed::new([0, 1, 0], [1, 0, 0], Vec3::ZERO, NORMAL).id());
        assert_ne!(a.id(), Placed::new([1, 1, 0], [0, 0, 1], Vec3::ZERO, NORMAL).id());
    }

    #[test]
    fn adresse_youtube() {
        assert_eq!(youtube_url(""), HOME_URL);
        assert_eq!(youtube_url("  https://youtu.be/x "), "https://youtu.be/x");
        assert_eq!(
            youtube_url("chat piano"),
            "https://www.youtube.com/results?search_query=chat+piano"
        );
        assert_eq!(
            youtube_url("été & co"),
            "https://www.youtube.com/results?search_query=%C3%A9t%C3%A9+%26+co"
        );
    }

    #[test]
    fn point_de_la_page() {
        assert_eq!(page_point([0.0, 0.0]), (0, 0));
        assert_eq!(page_point([0.5, 0.5]), (640, 360));
        assert_eq!(page_point([1.0, 1.0]), (1279, 719));
    }

    #[test]
    fn lit_les_enregistrements_du_navigateur() {
        let rec = |tag: &[u8; 4], id: u32, a: u32, b: u32, data: &[u8]| {
            let mut v = tag.to_vec();
            for n in [id, a, b] {
                v.extend(n.to_le_bytes());
            }
            v.extend(data);
            v
        };
        let mut data = rec(b"MLBF", 7, 2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        data.extend(rec(b"MLBK", 7, 1, 0, &[]));
        data.extend(rec(b"MLBS", 7, 2, 0, b"{}"));
        data.extend(rec(b"MLBW", 7, 2, 0, &[]));
        data.extend(rec(b"MLBH", 7, 3, 0, &[]));
        // (v377) Le son d'une vidéo : trois bandes dans `a`.
        data.extend(rec(b"MLBA", 7, 200 | 120 << 8 | 7 << 16, 0, &[]));
        let inbox = std::sync::Arc::new(std::sync::Mutex::new(Inbox::default()));
        read_records(&data[..], inbox.clone());
        let i = inbox.lock().unwrap();
        assert_eq!(i.frames[&7], (2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(
            i.events,
            vec![
                (7, Event::Editing(true)),
                (7, Event::State("{}".into())),
                (7, Event::Scroll(2)),
                (7, Event::History(3)),
                (7, Event::Sound([200, 120, 7]))
            ]
        );
        assert!(page_ad(r#"{"u":"x","t":3,"p":false,"a":true}"#));
        assert!(!page_ad(r#"{"u":"x","t":3,"p":false,"a":false}"#) && !page_ad("{}"));
    }

    #[test]
    fn icone_16_par_16() {
        assert!(PIXELS.iter().all(|r| r.chars().count() == 16));
        assert!(pixels().count() > 100);
    }
}

/// (v398) `logs\essai-plein-ecran.demande` : l'essai réel du plein écran
/// (`essai_plein_ecran`), lancé à part (ce programme même, `--essai-plein-ecran`), sans rien
/// changer au jeu ; la demande devient `essai-plein-ecran.en-cours`, puis `.fait`.
fn essai_demande() {
    let logs = minelib_assets::data_dir().join("logs");
    let demande = logs.join("essai-plein-ecran.demande");
    if !demande.is_file() {
        return;
    }
    if std::fs::rename(&demande, logs.join("essai-plein-ecran.en-cours")).is_err() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--essai-plein-ecran")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Pas de fenêtre de console.
        cmd.creation_flags(0x0800_0000);
    }
    match cmd.spawn() {
        Ok(_) => log::info!("écrans vidéo : essai du plein écran lancé (logs\\essai-plein-ecran.txt)"),
        Err(e) => log::warn!("écrans vidéo : essai du plein écran non lancé : {e}"),
    }
}

/// (v398) « C'est toujours pas bon, fais des essais réels sur mon PC pour corriger ça, à coup
/// sûr » (le propriétaire, 29/11, 16 h 39). Sur son PC, la page était bien en plein écran (le
/// navigateur le disait), mais la télé du jeu montrait du noir. `minelib.exe
/// --essai-plein-ecran` : le vrai navigateur des écrans (Edge WebView2, ce programme même),
/// dans des sessions à part (`ecrans-edge-8` et suivantes, sans toucher à celle du jeu), sur
/// une vraie vidéo de YouTube, sans le son, met la vidéo en plein écran comme le jeu (double
/// clic) puis par le bouton du lecteur, et écrit ce que la télé en aurait montré : la
/// luminosité des images capturées, combien il en arrive, l'état de la page
/// (`logs\essai-plein-ecran.txt`) et quelques images (`logs\essai-plein-ecran-*.png`). Une
/// série par jeu d'arguments de Chromium, lus dans `logs\essai-plein-ecran.en-cours` (une ligne
/// par série, la ligne vide pour ceux du jeu). Le jeu le lance quand il trouve
/// `logs\essai-plein-ecran.demande` (voir `Displays::essai_demande`). Code de sortie : 0 fini,
/// 1 navigateur non lancé.
pub fn essai_plein_ecran(video: &str) -> i32 {
    use std::fmt::Write as _;
    let logs = minelib_assets::data_dir().join("logs");
    let _ = std::fs::create_dir_all(&logs);
    let chemin = logs.join("essai-plein-ecran.txt");
    let t0 = std::time::Instant::now();
    let rapport = std::cell::RefCell::new(String::new());
    let note = |s: &str| {
        let mut r = rapport.borrow_mut();
        let _ = writeln!(r, "{:7.2} s  {s}", t0.elapsed().as_secs_f32());
        let _ = std::fs::write(&chemin, r.as_bytes());
    };
    let demande = logs.join("essai-plein-ecran.en-cours");
    let texte = std::fs::read_to_string(&demande).unwrap_or_default();
    let video = texte
        .lines()
        .find_map(|l| l.trim().strip_prefix("video=").map(str::to_string))
        .filter(|v| crate::watch::valid_id(v))
        .unwrap_or_else(|| video.to_string());
    let video = video.as_str();
    // Des essais à soi : `essai=<nom>|<ce que c'est>|<commande>;;<commande>…` (commandes du
    // navigateur pour l'onglet 1 : `focus 1`, `double 1`, `key 1 f`, `eval 1 <script>`).
    let a_soi: Vec<(String, String, Vec<String>)> = texte
        .lines()
        .filter_map(|l| l.trim().strip_prefix("essai="))
        .filter_map(|l| {
            let mut it = l.splitn(3, '|');
            let (nom, quoi, cmds) = (it.next()?, it.next()?, it.next()?);
            Some((
                nom.to_string(),
                quoi.to_string(),
                cmds.split(";;").map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect(),
            ))
        })
        .collect();
    let mut series: Vec<String> = texte
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.starts_with('#') && !l.starts_with("video=") && !l.starts_with("essai="))
        .collect();
    if series.iter().all(|l| l.is_empty()) {
        series = vec![
            String::new(),
            "--disable-direct-composition-video-overlays".into(),
            String::new(),
        ];
    }
    note(&format!(
        "essai du plein écran, version {}, vidéo {video}, {} séries",
        crate::update::VERSION,
        series.len()
    ));
    // Ce que la télé montrerait : taille, luminosité moyenne (0 à 255), part des points
    // qui ne sont pas noirs.
    let mesure = |f: &Frame| -> (u32, u32, f32, f32) {
        let (w, h, px) = f;
        let (mut somme, mut clairs, mut n) = (0u64, 0u64, 0u64);
        for p in px.chunks_exact(4).step_by(7) {
            let l = (u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])) / 3;
            somme += l;
            clairs += u64::from(l > 24);
            n += 1;
        }
        let n = n.max(1) as f32;
        (*w, *h, somme as f32 / n, clairs as f32 / n)
    };
    let png = |f: &Frame, nom: &str| -> String {
        let (w, h, px) = f;
        let mut img = image::RgbImage::new(*w, *h);
        for (i, p) in img.pixels_mut().enumerate() {
            let k = i * 4;
            if k + 3 < px.len() {
                *p = image::Rgb([px[k + 2], px[k + 1], px[k]]);
            }
        }
        let f = logs.join(format!("essai-plein-ecran-{nom}.png"));
        match img.save(&f) {
            Ok(()) => format!("image {nom}"),
            Err(e) => format!("image non enregistrée ({e})"),
        }
    };
    for (k, args) in series.iter().enumerate() {
        let k = k as u32;
        note(&format!(
            "=== série {} : {} ===",
            k + 1,
            if args.is_empty() { "arguments du jeu" } else { args.as_str() }
        ));
        std::env::set_var("MINELIB_EDGE_ARGS", args);
        let Ok(mut b) = Browser::start(7 + k, "noire", 0.0) else {
            note("navigateur non lancé");
            return 1;
        };
        let mut etat = String::new();
        let mut image: Option<Frame> = None;
        let mut recues = 0u32;
        // Les nouvelles du navigateur pendant `s` secondes ; rend les images reçues.
        let mut attendre = |b: &mut Browser, etat: &mut String, image: &mut Option<Frame>, s: f32| -> u32 {
            let fin = std::time::Instant::now() + std::time::Duration::from_secs_f32(s);
            let mut n = 0;
            while std::time::Instant::now() < fin {
                let (mut f, ev) = b.take();
                if let Some(i) = f.remove(&1) {
                    *image = Some(i);
                    n += 1;
                }
                for (id, e) in ev {
                    if let (1, Event::State(j)) = (id, e) {
                        *etat = j;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            recues += n;
            n
        };
        let resume = |etat: &str, image: &Option<Frame>, n: u32, s: f32| -> String {
            let v: serde_json::Value = serde_json::from_str(etat).unwrap_or_default();
            let img = match image {
                Some(f) => {
                    let (w, h, l, c) = mesure(f);
                    format!("télé {w}×{h} lum {l:.0} clair {:.0} %", c * 100.0)
                }
                None => "pas d'image".into(),
            };
            format!(
                "{img}, {:.1} images/s ; page : plein écran {}, {} à {:.1} s{}",
                n as f32 / s.max(0.1),
                if v.get("fs").and_then(|x| x.as_bool()).unwrap_or(false) { "OUI" } else { "non" },
                if v.get("p").and_then(|x| x.as_bool()).unwrap_or(true) { "en pause" } else { "joue" },
                v.get("t").and_then(|x| x.as_f64()).unwrap_or(-1.0),
                if v.get("a").and_then(|x| x.as_bool()).unwrap_or(false) { ", PUB" } else { "" },
            )
        };
        // Comme le jeu : le volet à côté, la vidéo dans l'écran.
        b.send(&format!("cote 2 {VOLET_W} {PAGE_H}"));
        b.send(&format!("open 2 {}", crate::edge::scripts::VOLET));
        b.send(&format!("open 1 {}", crate::watch::watch_url(video, 0.0)));
        // La page d'accord sur les cookies d'une session neuve : « Tout refuser ».
        const REFUSER_JS: &str = "(()=>{const b=[...document.querySelectorAll('button,[role=button]')].find(x=>/^\\s*(Tout refuser|Reject all)\\s*$/i.test(x.innerText||x.getAttribute('aria-label')||''));if(b)b.click();})()";
        const DIAG_JS: &str = "(()=>{if(window.__mlb_essai)return;window.__mlb_essai=1;const D=m=>{try{window.chrome.webview.postMessage('__minelib_diag__essai plein écran : '+m)}catch(e){}};document.addEventListener('fullscreenchange',()=>D(document.fullscreenElement?'entré ('+(document.fullscreenElement.id||document.fullscreenElement.tagName)+')':'sorti'));document.addEventListener('fullscreenerror',()=>D('refusé par le navigateur'));})()";
        let mut joue = 0.0;
        let mut vu = String::new();
        let mut pret = false;
        for _ in 0..120 {
            let n = attendre(&mut b, &mut etat, &mut image, 0.5);
            let v: serde_json::Value = serde_json::from_str(&etat).unwrap_or_default();
            let u = v.get("u").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let r = format!("{} ({})", resume(&etat, &image, n, 0.5), u.chars().take(60).collect::<String>());
            if r.split(" lum ").next() != vu.split(" lum ").next() || u.contains("consent") {
                note(&format!("chargement : {r}"));
                vu = r;
            }
            // (L'accord sur les cookies est aussi une fenêtre dans la page de YouTube.)
            b.send(&format!("eval 1 {REFUSER_JS}"));
            let ok = v.get("t").and_then(|x| x.as_f64()).unwrap_or(-1.0) >= 0.0
                && !v.get("p").and_then(|x| x.as_bool()).unwrap_or(true)
                && !v.get("a").and_then(|x| x.as_bool()).unwrap_or(false)
                && u.contains("watch");
            joue = if ok { joue + 0.5 } else { 0.0 };
            if joue >= 4.0 {
                pret = true;
                break;
            }
        }
        if !pret {
            note(&format!("la vidéo n'a pas joué hors pub en 60 s : série arrêtée ({})", resume(&etat, &image, 0, 1.0)));
            if let Some(f) = &image {
                note(&png(f, &format!("{}-jamais", k + 1)));
            }
            drop(b);
            std::thread::sleep(std::time::Duration::from_secs(3));
            continue;
        }
        b.send(&format!("eval 1 {DIAG_JS}"));
        b.send(&format!("eval 1 {REFUSER_JS}"));
        let n = attendre(&mut b, &mut etat, &mut image, 2.0);
        note(&format!("la vidéo joue : {}", resume(&etat, &image, n, 2.0)));
        if let Some(f) = &image {
            note(&png(f, &format!("{}-0-avant", k + 1)));
        }
        // Les façons d'y aller : comme le jeu (double clic, l'écran ayant le focus), puis le
        // bouton du lecteur (un appui de touche pour l'activation, le bouton cliqué par script).
        let bouton = "eval 1 (()=>{const p=document.querySelector('#movie_player');const b=p&&p.querySelector('.ytp-fullscreen-button');if(b&&!document.fullscreenElement)b.click();})()".to_string();
        let essais: Vec<(String, String, Vec<String>)> = if a_soi.is_empty() {
            vec![
                ("A".into(), "double clic sur le lecteur (comme le jeu)".into(), vec!["focus 1".into(), "double 1".into()]),
                ("B".into(), "touche F puis bouton du lecteur".into(), vec!["focus 1".into(), "key 1 f".into(), bouton]),
            ]
        } else {
            a_soi.clone()
        };
        for (lettre, quoi, action) in essais {
            // Hors plein écran (et sans le style d'un essai d'avant), la vidéo qui joue.
            b.send(&format!("largeur 1 {PAGE_W}"));
            b.send("eval 1 (()=>{if(document.fullscreenElement)document.exitFullscreen();const s=document.getElementById('__mlb_plein');if(s)s.remove();document.documentElement.classList.remove('mlb-plein');window.dispatchEvent(new Event('resize'));const v=document.querySelector('video');if(v&&v.paused)v.play();})()");
            let n = attendre(&mut b, &mut etat, &mut image, 3.0);
            note(&format!("--- essai {}{lettre} : {quoi} ; avant : {}", k + 1, resume(&etat, &image, n, 3.0)));
            // Commandes du navigateur, et deux à soi : `pause <s>` (attendre), `image <nom>`
            // (l'image et l'état à cet instant).
            for c in &action {
                if let Some(x) = c.strip_prefix("pause ") {
                    let s = x.trim().parse::<f32>().unwrap_or(1.0).clamp(0.0, 30.0);
                    attendre(&mut b, &mut etat, &mut image, s);
                } else if let Some(nom) = c.strip_prefix("image ") {
                    let n = attendre(&mut b, &mut etat, &mut image, 0.3);
                    let img = match &image {
                        Some(f) => format!(" ; {}", png(f, &format!("{}{lettre}-{}", k + 1, nom.trim()))),
                        None => String::new(),
                    };
                    note(&format!("  {} : {}{img}", nom.trim(), resume(&etat, &image, n, 0.3)));
                } else {
                    b.send(c);
                }
            }
            let mut deja = 0.0;
            for t in [1.0f32, 2.0, 4.0, 8.0] {
                let n = attendre(&mut b, &mut etat, &mut image, t - deja);
                let pas = t - deja;
                deja = t;
                let img = match (&image, t == 2.0 || t == 8.0) {
                    (Some(f), true) => format!(" ; {}", png(f, &format!("{}{lettre}-{t:.0}s", k + 1))),
                    _ => String::new(),
                };
                note(&format!("  à {t:.0} s : {}{img}", resume(&etat, &image, n, pas)));
            }
        }
        note(&format!("fin de la série {} ({recues} images reçues)", k + 1));
        drop(b);
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    note("fin de l'essai (ce qu'en dit le navigateur : navigateur-sortie.log)");
    let _ = std::fs::rename(&demande, logs.join("essai-plein-ecran.fait"));
    0
}
