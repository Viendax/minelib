//! Couche plateforme : fenêtre, boucle d'événements, entrées, temps.
//! Windows, Linux et macOS passent par `winit`, le reste du moteur
//! ne dépend jamais directement d'un système d'exploitation.
//!
//! Les touches sont des **touches physiques** (`KeyCode`) : `KeyW` est la touche
//! en haut à gauche du pavé de déplacement, c'est-à-dire Z sur un clavier AZERTY.

mod manette;
pub mod passkey;
pub mod sysmon;
pub use manette::{Pad, PadButton, PadKind, Pads};

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, Touch, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{CursorGrabMode, Window, WindowId};

pub use winit::keyboard::KeyCode;
pub use winit::window::Window as PlatformWindow;

/// (v477) Téléphone ou tablette (iOS, Android) : commandes tactiles, clavier à l'écran, pas de
/// curseur à capturer. Sur PC rien de tout ça ne joue (les touchers d'un écran tactile de PC
/// restent traités par Windows comme avant). (v490) Sauf en jeu : les doigts d'un écran tactile
/// de PC vont eux aussi aux commandes tactiles du jeu (`Input::fingers`).
pub const MOBILE: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// (v477) Un champ de texte a la main pendant cette image (le jeu l'appelle en le dessinant,
/// voir `want_text_input`) : sur téléphone, le clavier à l'écran s'ouvre, et se ferme dès
/// qu'aucun champ n'en veut plus.
static TEXT_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v477) À appeler en dessinant un champ de texte qui a la main (tchat, nom, mot de passe…) :
/// sur téléphone, ouvre le clavier à l'écran pour cette image. Rien ailleurs.
pub fn want_text_input() {
    TEXT_WANTED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// (v520) PC : un champ de texte a-t-il voulu le clavier pendant l'image dessinée
/// (`want_text_input`), et un champ a-t-il été cliqué (`text_field`) ? Repris par le jeu à
/// chaque image : le clavier à l'écran de la manette. Sur téléphone, c'est la plateforme qui
/// s'en sert (le clavier du système) : toujours (faux, faux).
pub fn take_text_wanted() -> (bool, bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if MOBILE {
        return (false, false);
    }
    (
        TEXT_WANTED.swap(false, Relaxed),
        FIELD_TAPPED.swap(false, Relaxed),
    )
}

/// (v484) Téléphone : un champ de texte des menus a la main pendant cette image.
static FIELD_FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// (v484) Téléphone : un champ de texte des menus vient d'être touché.
static FIELD_TAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// (v484) Téléphone : le joueur a fermé le clavier à l'écran au-dessus d'un champ qui garde la
/// main (voir `keyboard_closed_after`).
static KEYBOARD_CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v484) À appeler en dessinant un champ de texte des menus : `focused`, il a la main (le
/// clavier à l'écran s'ouvre, sauf si le joueur l'a fermé) ; `tapped`, le joueur vient de le
/// toucher (le clavier se rouvre). Rien sur PC.
pub fn text_field(focused: bool, tapped: bool) {
    use std::sync::atomic::Ordering::Relaxed;
    if tapped {
        FIELD_TAPPED.store(true, Relaxed);
    }
    if focused {
        FIELD_FOCUSED.store(true, Relaxed);
        if !KEYBOARD_CLOSED.load(Relaxed) {
            want_text_input();
        }
    }
}

/// (v484) « je suis bloqué dans le clavier dès que j'en ouvre un » (Viendax, sur iPhone) : dans
/// les formulaires du compte, un champ a toujours la main, et le clavier à l'écran ne se fermait
/// jamais (il couvre plus de la moitié de l'écran en paysage). Le joueur le ferme maintenant
/// d'une tape hors des champs, ou par « Retour » (Entrée), même si le champ garde la main ; une
/// tape sur un champ le rouvre. Dès qu'aucun champ n'a la main, c'est oublié : le prochain champ
/// qui la prend ouvre le clavier, comme avant. (v526) `tap` : le doigt qui se relève (l'appui
/// d'un bouton est compté avant que le clavier parte et que l'interface redescende).
fn keyboard_closed_after(
    closed: bool,
    field_focused: bool,
    field_tapped: bool,
    shown: bool,
    tap: bool,
    enter: bool,
) -> bool {
    if field_tapped || !field_focused {
        false
    } else if shown && (tap || enter) {
        true
    } else {
        closed
    }
}

/// (v490) Les bords de l'écran où rien d'important ne doit se trouver (pixels : gauche, haut,
/// droite, bas) : l'encoche de la caméra, les coins arrondis, le trait d'accueil de l'iPhone.
/// Zéro sur PC. Demande de Viendax (12 décembre) : « aucun affichage important sur les
/// interfaces du jeu au niveau d'où se trouvent les encoches caméra […] qu'on ne se retrouve
/// jamais avec un bouton inatteignable ou du texte impossible à lire ».
static BORDS: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([0.0; 4]);
/// (v490) La zone des gestes du système au bas de l'écran (pixels : gauche, droite, hauteur
/// depuis le bas ; hauteur 0 : aucune) : un doigt qui s'y pose ne commande rien dans le jeu.
static GESTES: std::sync::Mutex<[f32; 3]> = std::sync::Mutex::new([0.0; 3]);

/// (v490) Les bords sûrs de l'écran (voir `BORDS`) : gauche, haut, droite, bas, en pixels.
pub fn safe_insets() -> [f32; 4] {
    BORDS.lock().map(|b| *b).unwrap_or([0.0; 4])
}

/// (v490) Pose les bords sûrs (iPhone : la plateforme le fait ; Android : le jeu, qui les lit
/// de son activité Java ; essais sur PC : `MINELIB_BORDS=gauche,haut,droite,bas`).
pub fn set_safe_insets(b: [f32; 4]) {
    let b = b.map(|v| if v.is_finite() { v.clamp(0.0, 4096.0) } else { 0.0 });
    if let Ok(mut g) = BORDS.lock() {
        if *g != b {
            log::info!("écran : bords sûrs gauche {}, haut {}, droite {}, bas {} (pixels)", b[0], b[1], b[2], b[3]);
            *g = b;
        }
    }
}

/// (v490) Pose la zone des gestes du système au bas de l'écran : de `gauche` à `droite`, sur
/// `hauteur` pixels depuis le bas (voir `GESTES`).
pub fn set_gesture_zone(gauche: f32, droite: f32, hauteur: f32) {
    if let Ok(mut g) = GESTES.lock() {
        *g = [gauche, droite, hauteur.clamp(0.0, 4096.0)];
    }
}

/// (v490) Le point `pos` (pixels) est-il dans la zone des gestes du système, pour un écran de
/// `size` pixels ? « Quand je touche l'écran de tout en bas, vraiment tout en bas, vers le
/// milieu […] tu ne fais pas bouger la tête du joueur, car il attrape sa barre pour partir de
/// l'application » (Viendax, sur iPhone 13).
fn in_gesture_zone(pos: (f64, f64), size: (f64, f64)) -> bool {
    let [g, d, h] = GESTES.lock().map(|z| *z).unwrap_or([0.0; 3]);
    h > 0.0 && pos.1 >= size.1 - f64::from(h) && pos.0 >= f64::from(g) && pos.0 <= f64::from(d)
}

/// (v490) iPhone : le trait d'accueil. En paysage sur un iPhone 13 (844 × 390 points), il fait
/// 217 points de large au milieu du bas (mesuré sur la capture de Viendax : 652 pixels sur
/// 2 532), à 8 points du bord, dans une bande de 21 points (le bord sûr du bas). La zone des
/// gestes : cette bande, sur le trait et un tiers de sa largeur de chaque côté (la place d'un
/// pouce qui le vise). Sans bord sûr en bas (iPhone à bouton) : rien.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn home_indicator_zone(width: f32, bas: f32) -> [f32; 3] {
    let trait_ = width * 217.0 / 844.0;
    let demi = trait_ / 2.0 + trait_ / 3.0;
    [width / 2.0 - demi, width / 2.0 + demi, bas]
}

/// (v490) iPhone : les bords sûrs et la zone du trait d'accueil, d'après la fenêtre (winit y
/// donne l'écran entier par `outer_*` et la zone sûre par `inner_*`).
#[cfg(target_os = "ios")]
fn ios_edges(w: &Window) {
    let (o, i) = (w.outer_size(), w.inner_size());
    let (l, t) = match (w.outer_position(), w.inner_position()) {
        (Ok(op), Ok(ip)) => ((ip.x - op.x).max(0) as f32, (ip.y - op.y).max(0) as f32),
        _ => ((o.width.saturating_sub(i.width) / 2) as f32, 0.0),
    };
    let r = (o.width as f32 - i.width as f32 - l).max(0.0);
    let b = (o.height as f32 - i.height as f32 - t).max(0.0);
    set_safe_insets([l, t, r, b]);
    let z = home_indicator_zone(o.width as f32, b);
    set_gesture_zone(z[0], z[1], z[2]);
}

/// (v490) Le jeu fait lui-même ses commandes tactiles en jeu (joysticks, boutons, poser et
/// casser au doigt : `Input::fingers`) : la plateforme ne traduit alors plus les doigts en
/// touches et en souris que dans les interfaces.
static GAME_TOUCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v498) La fenêtre du jeu a-t-elle la main (au premier plan) ? « Quand le jeu se relance tout
/// seul, s'il n'était pas en focus, ne le fais pas passer devant ; si tu ne peux pas le remettre
/// où il était, derrière, démarre-le réduit » (Viendax, 12 décembre) : le jeu qui se relance
/// (mise à jour, bouton ↻) le dit au nouveau par `BACKGROUND_ENV`.
static WINDOW_FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v498) La fenêtre du jeu a-t-elle la main (voir `WINDOW_FOCUSED`) ?
pub fn window_focused() -> bool {
    WINDOW_FOCUSED.load(std::sync::atomic::Ordering::Relaxed)
}

/// (v498) Donnée au jeu relancé quand l'ancien n'avait pas la main : sa fenêtre s'ouvre réduite,
/// sans prendre la main ni passer devant (`App::start`). (v503) Sous Windows, elle dit aussi où
/// était la fenêtre (`Place`, `relaunch_background`) : le jeu relancé la remet là, sans prendre
/// la main.
pub const BACKGROUND_ENV: &str = "MINELIB_ARRIERE_PLAN";

/// (v503) Comment la fenêtre du jeu apparaît (`App::start`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    /// Lancé par le joueur, ou relancé par un jeu qui avait la main : elle prend la main.
    Focused,
    /// Relancé par un jeu sans la main, sans savoir où était sa fenêtre : réduite (v498).
    Minimized,
    /// (v503) Relancé par un jeu sans la main, sous Windows : là où était sa fenêtre.
    Placed(Place),
}

/// (v503) Où était la fenêtre d'un jeu qui se relance sans avoir la main (`BACKGROUND_ENV`) :
/// « le jeu s'est ouvert minimisé alors qu'il était pas minimisé ni derrière une autre fenêtre »
/// (Viendax, 12 décembre, 19 h 47).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Visible (sans la main) ; sinon réduite (ou cachée) : le jeu relancé s'ouvre réduit.
    pub visible: bool,
    /// Son rectangle quand elle n'est ni agrandie ni réduite (gauche, haut, droite, bas ; le
    /// `rcNormalPosition` de Windows).
    pub rect: (i32, i32, i32, i32),
    /// Agrandie (réduite : elle se rouvrira agrandie).
    pub max: bool,
    /// (v507) En plein écran : le jeu relancé la rouvre agrandie sur cet écran, sans la main ;
    /// le plein écran revient quand elle prend la main (`focus_pending`).
    pub full: bool,
    /// La fenêtre visible juste au-dessus d'elle (Windows : son numéro ; 0 : aucune) : le jeu
    /// relancé se glisse dessous, donc derrière les mêmes fenêtres.
    pub above: isize,
}

/// (v503) Le texte de `BACKGROUND_ENV` pour `place` (lu par `parse_background`).
#[cfg(any(windows, test))]
fn background_value(place: &Place) -> String {
    let (l, t, r, b) = place.rect;
    // (v507) La taille : 0, 1 agrandie, 2 en plein écran.
    format!(
        "{};{l},{t},{r},{b};{};{}",
        if place.visible { "visible" } else { "reduite" },
        if place.full { 2 } else { u8::from(place.max) },
        place.above
    )
}

/// (v503) Où était la fenêtre (`background_value`) ; `None` pour « 1 » (un jeu d'avant la
/// v503, ou sans fenêtre connue) ou un texte qui ne se lit pas : réduite, sans plus.
fn parse_background(v: &str) -> Option<Place> {
    let mut it = v.split(';');
    let visible = match it.next()? {
        "visible" => true,
        "reduite" => false,
        _ => return None,
    };
    let r = it
        .next()?
        .split(',')
        .map(|x| x.parse::<i32>().ok())
        .collect::<Option<Vec<_>>>()?;
    let [l, t, rr, b] = r[..] else {
        return None;
    };
    if rr <= l || b <= t {
        return None;
    }
    let (max, full) = match it.next()? {
        "0" => (false, false),
        "1" => (true, false),
        // (v507) En plein écran.
        "2" => (false, true),
        _ => return None,
    };
    let above = it.next()?.parse::<isize>().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some(Place {
        visible,
        rect: (l, t, rr, b),
        max,
        full,
        above,
    })
}

/// (v507) Relancé sans la main (`Start`), la fenêtre ne l'a pas encore eue : le jeu attend pour
/// passer en plein écran. winit active la fenêtre en y passant (« les fenêtres en plein écran
/// doivent avoir la main pour passer devant la barre des tâches ») : elle prendrait la main, ou
/// son bouton clignoterait dans la barre des tâches. « Si tu joues en plein écran, une relance
/// faite pendant que tu es ailleurs peut encore prendre la main au passage en plein écran » —
/// « bah règle » (Viendax, 12 décembre, 20 h 50).
static FOCUS_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v507) Voir `FOCUS_PENDING`.
pub fn focus_pending() -> bool {
    FOCUS_PENDING.load(std::sync::atomic::Ordering::Relaxed)
}

/// (v507) Un rectangle de taille `size` (au plus celle de `screen`), au centre de `screen`
/// (gauche, haut, droite, bas).
#[cfg(any(windows, test))]
fn centered(screen: (i32, i32, i32, i32), size: (i32, i32)) -> (i32, i32, i32, i32) {
    let (l, t, r, b) = screen;
    let (w, h) = (
        size.0.clamp(1, (r - l).max(1)),
        size.1.clamp(1, (b - t).max(1)),
    );
    let (x, y) = (l + (r - l - w) / 2, t + (b - t - h) / 2);
    (x, y, x + w, y + h)
}

/// (v503) Ce que le jeu relancé doit savoir de cette fenêtre (`BACKGROUND_ENV`) : rien si elle a
/// la main (il la prendra) ; sinon, sous Windows, où elle est (`Place`) ; ailleurs, ou sans
/// fenêtre connue, « 1 » (il s'ouvrira réduit).
pub fn relaunch_background() -> Option<String> {
    if window_focused() {
        return None;
    }
    #[cfg(windows)]
    if let Some(place) = win_place::of_game_window() {
        return Some(background_value(&place));
    }
    Some("1".to_string())
}

/// (v490) Voir `GAME_TOUCH`.
pub fn set_game_touch(oui: bool) {
    GAME_TOUCH.store(oui, std::sync::atomic::Ordering::Relaxed);
}

/// (v524) Les images du jeu que la carte a finies depuis le lancement (`set_frames_finished`) :
/// chacune est à l'écran au rafraîchissement suivant. L'iPhone y attend la fin de son écran de
/// lancement (`ios_splash`).
static FRAMES_FINISHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// (v524) Le jeu dit, à chaque image, combien de ses images la carte a finies
/// (`Renderer::frames_finished`).
pub fn set_frames_finished(n: u64) {
    FRAMES_FINISHED.store(n, std::sync::atomic::Ordering::Relaxed);
}

/// (v524) Voir `FRAMES_FINISHED`.
pub fn frames_finished() -> u64 {
    FRAMES_FINISHED.load(std::sync::atomic::Ordering::Relaxed)
}

/// (v524) L'écran de lancement de l'iPhone s'en va (`ios_splash`) : `finished` images du jeu
/// finies par la carte (deux : la première est à l'écran depuis au moins un rafraîchissement,
/// sous l'écran de lancement), ou `since` secondes passées sans (le jeu ne dessine rien : on
/// montre ce qu'il y a).
pub fn splash_can_go(finished: u64, since: f32) -> bool {
    finished >= 2 || since >= SPLASH_MAX_S
}

/// (v524) Voir `splash_can_go`.
pub const SPLASH_MAX_S: f32 = 15.0;

/// (v526) La barre de l'écran de lancement de l'iPhone (`ios_splash`) : sa part remplie à tant
/// de secondes de son départ, d'une image clé à l'autre en ligne droite, puis la dernière, gardée.
/// Elle avance pendant que le jeu prépare son rendu (plusieurs secondes sur le fil principal, où
/// rien ne se dessine) : c'est Core Animation qui la fait avancer, hors du jeu. « Le chargement
/// ne démarre pas tout de suite » (Viendax, 13 décembre) : elle restait vide jusque-là.
pub const SPLASH_BAR: [(f32, f32); 8] = [
    (0.0, 0.0),
    (0.5, 0.06),
    (1.0, 0.11),
    (2.0, 0.18),
    (3.0, 0.22),
    (5.0, 0.26),
    (8.0, 0.29),
    (12.0, 0.31),
];

/// (v526) Quand la barre de l'écran de lancement est partie (`ios_splash`).
static SPLASH_BAR_START: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// (v526) La part remplie de la barre de l'écran de lancement à `t` secondes de son départ
/// (`SPLASH_BAR`).
pub fn splash_bar_at(t: f32) -> f32 {
    let mut avant = SPLASH_BAR[0];
    for &(at, v) in &SPLASH_BAR[1..] {
        if t <= at {
            let f = ((t - avant.0) / (at - avant.0)).clamp(0.0, 1.0);
            return avant.1 + (v - avant.1) * f;
        }
        avant = (at, v);
    }
    avant.1
}

/// (v526) Où en est la barre de l'écran de lancement de l'iPhone, s'il y en a une : la barre du
/// jeu en repart (`startup_screen`), sans revenir en arrière quand il remplace l'écran.
pub fn splash_progress() -> Option<f32> {
    let start = (*SPLASH_BAR_START.lock().ok()?)?;
    Some(splash_bar_at(start.elapsed().as_secs_f32()))
}

/// (v490) Pixels par « dp » de l'écran (1/160 de pouce : la mesure des écrans d'Android ; le
/// point d'un iPhone vaut presque autant). 1 tant que la fenêtre n'est pas là. Les boutons
/// tactiles se mesurent avec : la même taille sous le pouce sur tous les écrans.
static DENSITY: std::sync::Mutex<f32> = std::sync::Mutex::new(1.0);

/// (v490) Voir `DENSITY`.
pub fn density() -> f32 {
    DENSITY.lock().map(|d| *d).unwrap_or(1.0)
}

/// (v490) Essais : la finesse est donnée par `MINELIB_DENSITE`, la fenêtre ne la change plus.
static DENSITY_FIXED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_density(d: f64) {
    if DENSITY_FIXED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Ok(mut g) = DENSITY.lock() {
        *g = if d.is_finite() { (d as f32).clamp(0.5, 8.0) } else { 1.0 };
    }
}

/// (v490) Le clavier à l'écran : ouvert ou non (posé par la boucle), la hauteur qu'il couvre au
/// bas de l'écran quand le système la dit (Android 11 et plus ; 0 sinon), et la hauteur de
/// l'écran (pour l'estimer sinon).
static KEYBOARD_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static KEYBOARD_INSET: std::sync::Mutex<(f32, f32)> = std::sync::Mutex::new((0.0, 0.0));
/// (v490) Le bas (pixels, sans le décalage du clavier) du champ de texte qui a la main pendant
/// cette image, s'il y en a un (voir `focused_field`).
static FIELD_BOTTOM: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);

/// (v490) La hauteur que le clavier à l'écran couvre au bas de l'écran (pixels) ; 0 s'il est
/// fermé (toujours 0 sur PC). Quand le système ne la dit pas (iPhone, Android 10 et moins) : un
/// peu plus de la moitié de l'écran, ce que prend un clavier en paysage.
pub fn keyboard_inset() -> f32 {
    if !KEYBOARD_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
        return 0.0;
    }
    let (connue, ecran) = KEYBOARD_INSET.lock().map(|k| *k).unwrap_or((0.0, 0.0));
    if connue > 0.0 {
        connue
    } else {
        ecran * 0.56
    }
}

/// (v520) PC : le clavier à l'écran du jeu (celui de la manette) est ouvert, et couvre tant de
/// pixels au bas de l'écran (`None` : fermé) ; les menus et le tchat remontent au-dessus, comme
/// sur téléphone (`keyboard_inset`). Sur téléphone, rien : c'est le clavier du système.
pub fn set_game_keyboard(px: Option<f32>) {
    if MOBILE {
        return;
    }
    KEYBOARD_OPEN.store(px.is_some(), std::sync::atomic::Ordering::Relaxed);
    if let Some(px) = px {
        set_keyboard_inset(px);
    }
}

/// (v490) La hauteur du clavier à l'écran dite par le système (0 : pas connue).
pub fn set_keyboard_inset(px: f32) {
    if let Ok(mut k) = KEYBOARD_INSET.lock() {
        k.0 = if px.is_finite() { px.clamp(0.0, 4096.0) } else { 0.0 };
    }
}

/// (v490) À appeler en dessinant le champ de texte qui a la main, avec le bas de sa case
/// (pixels de l'écran, comme s'il n'y avait pas de clavier) : sur téléphone, le jeu remonte
/// l'interface pour qu'il reste visible au-dessus du clavier (`take_focused_field`).
pub fn focused_field(bas: f32) {
    if let Ok(mut f) = FIELD_BOTTOM.lock() {
        *f = Some(f.map_or(bas, |b| b.max(bas)));
    }
}

/// (v490) Le bas du champ de texte qui avait la main à l'image d'avant, s'il y en avait un.
pub fn take_focused_field() -> Option<f32> {
    FIELD_BOTTOM.lock().ok().and_then(|mut f| f.take())
}

/// (v490) De combien remonter une interface de `hauteur` pixels pour que le champ dont le bas
/// est à `champ` reste visible au-dessus d'un clavier qui couvre `clavier` pixels (avec `marge`
/// pixels d'air), sans jamais remonter plus haut que le clavier lui-même.
pub fn keyboard_shift(champ: Option<f32>, clavier: f32, hauteur: f32, marge: f32) -> f32 {
    match champ {
        Some(c) if clavier > 0.0 => (c + marge - (hauteur - clavier)).clamp(0.0, clavier),
        _ => 0.0,
    }
}

/// (v490) Android : ouvre ou ferme le clavier à l'écran (donné par le jeu : il passe par son
/// activité Java, qui reçoit ce que tape n'importe quel clavier). Sans lui : winit.
static KEYBOARD_HOOK: std::sync::OnceLock<fn(bool)> = std::sync::OnceLock::new();

/// (v490) Donne la fonction qui ouvre (`true`) ou ferme le clavier à l'écran (voir
/// `KEYBOARD_HOOK`).
pub fn set_keyboard_hook(f: fn(bool)) {
    let _ = KEYBOARD_HOOK.set(f);
}

/// (v490) Texte tapé au clavier à l'écran, arrivé hors de la fenêtre (Android : l'activité Java
/// du jeu) : écrit dans les champs à l'image suivante, comme celui d'un clavier (voir
/// `Input::soft_text` : « \n » vaut Entrée, « \u{8} » efface).
static SOFT_TEXT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// (v490) Ajoute du texte tapé au clavier à l'écran (voir `SOFT_TEXT`).
pub fn push_text(text: &str) {
    if let Ok(mut t) = SOFT_TEXT.lock() {
        if t.len() < 8192 {
            t.push_str(text);
        }
    }
}

/// (v484) Taille en pixels de ce que la fenêtre affiche. Sur iPhone, `inner_size` de winit
/// n'est que la zone sûre (sans l'encoche ni le trait d'accueil), alors que l'image et les
/// touchers couvrent tout l'écran (comme `Resized`) : `outer_size`.
pub fn surface_size(w: &Window) -> winit::dpi::PhysicalSize<u32> {
    if cfg!(target_os = "ios") {
        w.outer_size()
    } else {
        w.inner_size()
    }
}

/// (v477) Android : l'appli que winit pilote, donnée par `android_main` avant `run`.
#[cfg(target_os = "android")]
static ANDROID_APP: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> =
    std::sync::OnceLock::new();

/// (v477) Android : donne à la plateforme l'appli reçue par `android_main` (à appeler avant
/// `run`, une fois).
#[cfg(target_os = "android")]
pub fn set_android_app(app: winit::platform::android::activity::AndroidApp) {
    let _ = ANDROID_APP.set(app);
}

/// (v250) Ctrl est tenu sans Alt : la touche appuyée est un raccourci (Ctrl+V…), pas du
/// texte. Alt Gr arrive sous Windows comme Ctrl + Alt droit : c'est du texte.
fn raccourci(held: &HashSet<KeyCode>) -> bool {
    (held.contains(&KeyCode::ControlLeft) || held.contains(&KeyCode::ControlRight))
        && !held.contains(&KeyCode::AltRight)
        && !held.contains(&KeyCode::AltLeft)
}

/// État des entrées pour l'image en cours.
#[derive(Default, Clone)]
pub struct Input {
    held: HashSet<KeyCode>,
    /// Moment de l'appui de chaque touche tenue (journal des touches rattrapées).
    pressed_at: std::collections::HashMap<KeyCode, Instant>,
    pressed: HashSet<KeyCode>,
    /// Touches physiquement enfoncées d'après le clavier lui-même (saisie brute), qui
    /// arrive même quand un logiciel (macro, superposition, pilote) intercepte ou avale
    /// les messages de Windows.
    raw_down: HashSet<KeyCode>,
    /// Touches relâchées d'après le clavier, à comparer à ce qu'en dit Windows.
    raw_released: Vec<(KeyCode, Instant)>,
    /// Répétitions automatiques reçues pour chaque touche tenue (nombre, dernière) : au
    /// relâchement d'une touche tenue longtemps, le journal dit ce que Windows et le
    /// clavier en disaient (pour trouver d'où vient une touche qui « reste enfoncée »).
    repeats: std::collections::HashMap<KeyCode, (u32, Instant)>,
    /// Dernier appui (neuf) d'une touche, quelle qu'elle soit : Windows ne répète que la
    /// dernière touche enfoncée.
    last_press: Option<Instant>,
    /// Touches relâchées parce que leurs répétitions se sont arrêtées (voir
    /// `release_silent_keys`) : une répétition qui revient les remet.
    soft: HashSet<KeyCode>,
    /// Retard du dernier message de clavier traité (ms) : temps entre le moment où
    /// Windows l'a daté et celui où le jeu l'a reçu ; et retards déjà signalés.
    msg_lag: u32,
    lag_warned: u32,
    /// Appareils d'où viennent les touches (saisie brute) : nom → numéro donné au journal.
    /// Sans nom : aucune touche physique derrière, c'est un logiciel qui tape (macro,
    /// script) ; `injected` le retient pour prévenir le joueur.
    key_devices: std::collections::HashMap<Option<String>, usize>,
    last_device: usize,
    injected: bool,
    /// La saisie brute du clavier arrive-t-elle (notée une fois) ?
    raw_seen: bool,
    /// La fenêtre a le clavier (les appuis ne sont pris que dans ce cas).
    focused: bool,
    /// Touches enfoncées puis relâchées dans la même image : gardées tenues jusqu'à la fin
    /// de l'image, pour que le jeu les voie au moins une fois (un appui très bref, ou un
    /// appui pendant une image longue, n'est jamais perdu).
    release_after_frame: Vec<KeyCode>,
    /// Appuis vus par le clavier lui-même (saisie brute) ou par l'état du système avant le
    /// message de Windows : quand, et par qui (pour mesurer le retard du message).
    early_press: std::collections::HashMap<KeyCode, (Instant, &'static str)>,
    /// Bilan des appuis (journal toutes les 5 minutes).
    press_stats: PressStats,
    /// Touches déjà signalées au journal (une fois chacune).
    #[cfg_attr(not(windows), allow(dead_code))]
    raw_warned: HashSet<KeyCode>,
    mouse_held: [bool; 3],
    mouse_pressed: [bool; 3],
    /// (v495) Boutons de la souris relâchés pendant cette image, et où était le curseur au
    /// dernier appui de chacun : la règle des boutons du jeu (un bouton n'agit qu'au relâcher,
    /// sur lui-même, d'un clic appuyé sur lui ; `released_on`).
    mouse_released: [bool; 3],
    press_cursor: [Option<(f32, f32)>; 3],
    /// Déplacement souris brut accumulé depuis l'image précédente (seulement si capturée).
    pub mouse_delta: (f64, f64),
    /// Molette : crans accumulés depuis l'image précédente (positif = vers le haut).
    pub scroll: f32,
    /// Le curseur est-il capturé par le jeu ?
    pub grabbed: bool,
    /// Position du curseur dans la fenêtre (pixels physiques), s'il est dedans.
    pub cursor: Option<(f32, f32)>,
    /// Texte tapé pendant l'image (saisie dans les champs de texte).
    pub text: String,
    /// Caractère réellement produit par chaque touche physique déjà pressée (disposition du
    /// clavier : « Z » pour la touche W d'un clavier AZERTY).
    pub key_labels: std::collections::HashMap<KeyCode, String>,
    /// (v490) Les doigts de l'écran tactile pendant cette image, tels quels et dans l'ordre :
    /// posés, déplacés, levés. Pour les commandes tactiles du jeu (ses joysticks, ses boutons,
    /// poser et casser au doigt) ; les interfaces, elles, reçoivent le premier doigt comme une
    /// souris.
    pub fingers: Vec<Finger>,
    /// (v499) La manette dont on se sert, à cette image (`None` : aucune manette branchée) :
    /// ses sticks, ses gâchettes, ses boutons. Le jeu en fait ses actions (`minelib::manette`).
    pub pad: Option<Pad>,
}

/// (v490) Un doigt sur l'écran tactile : lequel, ce qu'il fait, où (pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finger {
    pub id: u64,
    pub phase: FingerPhase,
    pub pos: (f32, f32),
}

/// (v490) Ce que fait un doigt : il se pose, glisse, se lève, ou le système le reprend (un
/// geste du système, une autre appli).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FingerPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// Bilan des appuis de touches : qui les a vus en premier, et le retard du message de
/// Windows sur le clavier lui-même.
#[derive(Default, Clone)]
struct PressStats {
    total: u32,
    /// Vus d'abord par la saisie brute, ou par l'état du système.
    by_raw: u32,
    by_state: u32,
    /// Message de Windows arrivé après coup : nombre, retard cumulé et pire (ms).
    late: u32,
    late_sum: f32,
    late_max: f32,
    /// Message d'appui de Windows qui n'est jamais arrivé (touche relâchée avant).
    missing: u32,
    /// Appuis que Windows donnait pour des répétitions (sa touche lui paraissait encore
    /// enfoncée) : pris comme de vrais appuis.
    as_repeat: u32,
    /// Touches enfoncées et relâchées dans la même image (gardées une image).
    taps: u32,
    since: Option<Instant>,
}

impl Input {
    /// Essais : appuie sur une touche pour cette image (et la tient).
    pub fn press(&mut self, k: KeyCode) {
        self.held.insert(k);
        self.pressed.insert(k);
    }

    /// (v482) Touche appuyée et relâchée dans cette même image, sans touche physique derrière
    /// (« Retour » du clavier à l'écran de l'iPhone) : le jeu la voit pressée une fois.
    fn tap(&mut self, code: KeyCode) {
        self.pressed.insert(code);
        self.held.insert(code);
        if !self.release_after_frame.contains(&code) {
            self.release_after_frame.push(code);
        }
    }

    /// (v490) Les mêmes entrées, vues d'une interface dessinée décalée de (`dx`, `dy`) pixels
    /// (dans les bords sûrs de l'écran, voir `safe_insets`) : son curseur compte depuis là.
    pub fn shifted(&self, dx: f32, dy: f32) -> Input {
        let shift = |p: Option<(f32, f32)>| p.map(|(x, y)| (x - dx, y - dy));
        Input {
            cursor: shift(self.cursor),
            // (v495) Où a commencé chaque clic, décalé pareil : la règle des boutons compare
            // les deux (`released_on`).
            press_cursor: self.press_cursor.map(shift),
            ..self.clone()
        }
    }

    /// (v482) Texte du clavier à l'écran de l'iPhone (chaque caractère arrive sans touche
    /// physique) : écrit dans les champs comme celui d'un clavier, et « Retour » (le
    /// caractère "\n") vaut Entrée pour cette image. (v490) Et « effacer » ("\u{8}", du
    /// clavier d'Android) vaut la touche Retour arrière.
    fn soft_text(&mut self, text: &str) {
        for c in text.chars() {
            if c == '\n' || c == '\r' {
                self.tap(KeyCode::Enter);
            } else if c == '\u{8}' {
                self.tap(KeyCode::Backspace);
            } else if !c.is_control() {
                self.text.push(c);
            }
        }
    }

    /// Essais : début d'une nouvelle image (touches toujours tenues, plus « pressées »).
    pub fn next_frame(&mut self) {
        self.pressed.clear();
        self.fingers.clear();
        self.text.clear();
        self.mouse_pressed = [false; 3];
        self.mouse_released = [false; 3];
        self.scroll = 0.0;
    }

    /// (v490) Tient la touche `k` dans ces entrées (et, si `presse`, la presse pour cette
    /// image) : les commandes tactiles du jeu passent par les touches réglées, sur une copie
    /// des entrées de l'image (rien à relâcher ensuite).
    pub fn hold(&mut self, k: KeyCode, presse: bool) {
        self.held.insert(k);
        if presse {
            self.pressed.insert(k);
        }
    }

    /// (v492) Ces entrées avec les seules touches que garde `garde` (tenues ou pressées), sans
    /// souris, sans molette, sans texte ni doigts : la télé en plein écran laisse au jeu ses
    /// touches de fonction (« les touches de fonction doivent fonctionner normalement »), le
    /// reste du clavier et la souris sont à la page.
    pub fn only_keys(&self, garde: impl Fn(KeyCode) -> bool) -> Input {
        let mut i = self.clone();
        i.held.retain(|k| garde(*k));
        i.pressed.retain(|k| garde(*k));
        i.drop_mouse_buttons();
        i.mouse_delta = (0.0, 0.0);
        i.scroll = 0.0;
        i.text.clear();
        i.fingers.clear();
        i
    }

    /// (v505) Ces entrées sans ce qui fait jouer au clavier et à la souris : seules les touches
    /// que garde `garde` restent (tenues ou pressées), sans boutons de souris, ni mouvement, ni
    /// molette ; les doigts, la manette et le texte restent. (Les familles du FPS en ligne : la
    /// souris dans une partie de manettes ne commande rien avant la manche suivante.)
    pub fn without_keyboard_mouse(&self, garde: impl Fn(KeyCode) -> bool) -> Input {
        let mut i = self.clone();
        i.held.retain(|k| garde(*k));
        i.pressed.retain(|k| garde(*k));
        i.drop_mouse_buttons();
        i.mouse_delta = (0.0, 0.0);
        i.scroll = 0.0;
        i
    }

    /// (v505) Un bouton de la souris pressé à cette image ?
    pub fn any_mouse_pressed(&self) -> bool {
        self.mouse_pressed.iter().any(|b| *b)
    }

    /// (v490) Plus aucun bouton de souris dans ces entrées : sur un PC à écran tactile, Windows
    /// fait aussi un clic de chaque toucher ; en jeu, c'est le doigt qui compte (les commandes
    /// tactiles), pas ce clic au centre de l'écran.
    pub fn drop_mouse_buttons(&mut self) {
        self.mouse_held = [false; 3];
        self.mouse_pressed = [false; 3];
        // (v495) Ni son relâcher (la règle des boutons agit au relâcher).
        self.mouse_released = [false; 3];
    }

    /// (v490) Une touche, un bouton ou un mouvement de la souris à cette image ? (Le joueur
    /// joue au clavier et à la souris : les commandes tactiles se cachent.)
    pub fn keyboard_or_mouse_used(&self) -> bool {
        !self.pressed.is_empty()
            || self.mouse_pressed.iter().any(|b| *b)
            || self.mouse_delta != (0.0, 0.0)
    }

    /// (v490) Pareil pour un bouton de la souris.
    pub fn hold_mouse(&mut self, b: Mouse, presse: bool) {
        self.mouse_held[b as usize] = true;
        if presse {
            self.mouse_pressed[b as usize] = true;
            // (v495) Où commence ce clic (la règle des boutons, `released_on`).
            self.press_cursor[b as usize] = self.cursor;
        }
    }

    /// (v236) Essais : enfonce un bouton de la souris pour cette image (et le tient).
    pub fn press_mouse(&mut self, b: Mouse) {
        self.mouse_pressed[b as usize] = true;
        self.mouse_held[b as usize] = true;
        self.press_cursor[b as usize] = self.cursor;
    }

    /// (v236) Essais : relâche un bouton de la souris.
    pub fn release_mouse(&mut self, b: Mouse) {
        self.mouse_held[b as usize] = false;
        self.mouse_released[b as usize] = true;
    }

    /// (v499) L'endroit où a commencé le clic du bouton `b` (le curseur de la manette : son
    /// appui est gardé d'une image à l'autre par le jeu, pas par la souris).
    pub fn set_mouse_pressed_at(&mut self, b: Mouse, at: Option<(f32, f32)>) {
        self.press_cursor[b as usize] = at;
    }

    /// (v495) Le bouton `b` de la souris a été relâché pendant cette image.
    pub fn mouse_released(&self, b: Mouse) -> bool {
        self.mouse_released[b as usize]
    }

    /// (v495) Où était le curseur au dernier appui du bouton `b` (pixels de la fenêtre).
    pub fn mouse_pressed_at(&self, b: Mouse) -> Option<(f32, f32)> {
        self.press_cursor[b as usize]
    }

    /// (v495) RÈGLE DES BOUTONS DU JEU (`claude/regles-des-boutons.md`) : un bouton (le
    /// rectangle `x`, `y`, `w`, `h`) n'agit qu'au relâcher du bouton `b` de la souris, et
    /// seulement si ce clic a été appuyé sur lui et relâché sur lui. « Si je clique sur un
    /// bouton, peu importe où dans le jeu, tant que je n'ai pas relâché le clic, tu ne valides
    /// pas l'action, et si le clic n'est pas relâché aussi sur le même bouton, tu ne valides
    /// pas l'action non plus » (Viendax, 12 décembre).
    pub fn released_on(&self, b: Mouse, x: f32, y: f32, w: f32, h: f32) -> bool {
        let inside = |p: Option<(f32, f32)>| {
            p.is_some_and(|(px, py)| px >= x && px < x + w && py >= y && py < y + h)
        };
        self.mouse_released(b) && inside(self.cursor) && inside(self.mouse_pressed_at(b))
    }

    pub fn held(&self, k: KeyCode) -> bool {
        self.held.contains(&k)
    }

    /// Une touche vient d'être enfoncée d'après `source` : tenue et « pressée » pour cette
    /// image, quel que soit le chemin qui l'a vue en premier (le clavier lui-même, l'état du
    /// système, ou le message de Windows).
    fn press_now(&mut self, code: KeyCode, source: &'static str) {
        let now = Instant::now();
        self.last_press = Some(now);
        self.soft.remove(&code);
        self.repeats.remove(&code);
        self.pressed.insert(code);
        self.held.insert(code);
        self.pressed_at.insert(code, now);
        self.release_after_frame.retain(|k| *k != code);
        self.press_stats.total += 1;
        match source {
            "message de Windows" => {}
            "clavier (saisie brute)" => {
                self.press_stats.by_raw += 1;
                self.early_press.insert(code, (now, source));
            }
            _ => {
                self.press_stats.by_state += 1;
                self.early_press.insert(code, (now, source));
            }
        }
    }

    /// Le message de Windows d'un appui déjà vu ailleurs arrive : son retard est noté.
    fn confirm_press(&mut self, code: KeyCode) {
        if let Some((at, source)) = self.early_press.remove(&code) {
            let ms = at.elapsed().as_secs_f32() * 1000.0;
            let st = &mut self.press_stats;
            st.late += 1;
            st.late_sum += ms;
            if ms > st.late_max {
                st.late_max = ms;
            }
            if ms >= 30.0 {
                log::info!(
                    "touche {code:?} : appui vu par {source} {ms:.0} ms avant le message de \
                     Windows (pris dès le premier)"
                );
            }
        }
    }

    /// Une touche tenue vient d'être relâchée : enlevée tout de suite, sauf si elle a été
    /// enfoncée dans cette même image (gardée jusqu'à la fin de l'image : le jeu la voit
    /// au moins une fois). `false` : elle n'était pas tenue.
    fn release_now(&mut self, code: KeyCode) -> bool {
        if !self.held.contains(&code) {
            return false;
        }
        if let Some((_, source)) = self.early_press.remove(&code) {
            self.press_stats.missing += 1;
            log::info!(
                "touche {code:?} : appui vu par {source}, relâchée sans que Windows ait envoyé \
                 son appui (pris quand même)"
            );
        }
        if self.pressed.contains(&code) {
            if !self.release_after_frame.contains(&code) {
                self.release_after_frame.push(code);
                self.press_stats.taps += 1;
            }
        } else {
            self.held.remove(&code);
        }
        true
    }

    /// Bilan des appuis, au journal toutes les 5 minutes (et à la fermeture : `force`).
    fn report_presses(&mut self, force: bool) {
        let st = &mut self.press_stats;
        let since = *st.since.get_or_insert_with(Instant::now);
        if st.total == 0 || (!force && since.elapsed().as_secs() < 300) {
            return;
        }
        if let Some(f) = filter_keys() {
            log::warn!("clavier : {f}");
        }
        log::info!(
            "clavier : {} appuis en {:.0} s ; vus d'abord par le clavier lui-même {} fois, par \
             l'état du système {} fois ; message de Windows en retard {} fois (moyenne {:.1} \
             ms, pire {:.0} ms), jamais arrivé {} fois ; donnés pour des répétitions par \
             Windows {} fois ; appuis plus brefs qu'une image {} (gardés une image)",
            st.total,
            since.elapsed().as_secs_f32(),
            st.by_raw,
            st.by_state,
            st.late,
            if st.late > 0 { st.late_sum / st.late as f32 } else { 0.0 },
            st.late_max,
            st.missing,
            st.as_repeat,
            st.taps
        );
        *st = PressStats {
            since: Some(Instant::now()),
            ..PressStats::default()
        };
    }

    /// Touche tenue longtemps dont Windows a cessé d'envoyer les répétitions : elle est
    /// relâchée, même si ni le message de relâchement ni l'état du système ne le disent
    /// (un logiciel qui avale le relâchement laisse Windows croire la touche enfoncée, et
    /// le joueur continuait d'avancer). Windows répète la dernière touche enfoncée au
    /// moins 2,5 fois par seconde tant qu'elle l'est : 0,7 s sans répétition, sans autre
    /// touche enfoncée depuis (qui aurait pris les répétitions pour elle), et c'est fini.
    /// Une répétition qui revient malgré tout la remet aussitôt.
    fn release_silent_keys(&mut self) {
        // Quand le clavier lui-même nous parle (saisie brute), c'est lui qui fait foi :
        // cette règle ne sert que s'il ne dit rien.
        if self.raw_seen {
            return;
        }
        let last_press = self.last_press;
        let silent: Vec<KeyCode> = self
            .held
            .iter()
            .copied()
            .filter(|code| {
                self.repeats.get(code).is_some_and(|&(n, last)| {
                    n >= 3
                        && last.elapsed().as_secs_f32() > 0.7
                        && last_press.is_none_or(|p| p <= last)
                })
            })
            .collect();
        for code in silent {
            self.held.remove(&code);
            self.note_release(code, "répétitions de Windows arrêtées");
            self.soft.insert(code);
        }
    }

    /// Une touche tenue vient d'être relâchée (d'après `source`) : tenue plus de 2 s,
    /// le journal garde de quoi comprendre une touche restée enfoncée trop longtemps
    /// (Windows envoyait-il encore des répétitions ? le clavier la disait-il enfoncée ?).
    fn note_release(&mut self, code: KeyCode, source: &str) {
        let held = self
            .pressed_at
            .get(&code)
            .map_or(0.0, |t| t.elapsed().as_secs_f32());
        let reps = self.repeats.remove(&code);
        if held < 2.0 && source != "répétitions de Windows arrêtées" {
            return;
        }
        let (n, last) = reps.map_or((0, f32::NAN), |r| (r.0, r.1.elapsed().as_secs_f32()));
        log::info!(
            "touche {code:?} relâchée à {:.3} s après {held:.2} s (vu par : {source}, message \
             reçu {} ms après sa date, clavier n° {}) ; {n} répétitions de Windows, la dernière \
             il y a {last:.2} s ; clavier brut : {}",
            uptime(),
            self.msg_lag,
            self.last_device,
            if !self.raw_seen {
                "pas de saisie brute"
            } else if self.raw_down.contains(&code) {
                "encore enfoncée"
            } else {
                "relâchée"
            }
        );
    }
    /// (v355) La fenêtre du jeu est au premier plan (elle a le clavier).
    pub fn focused(&self) -> bool {
        self.focused
    }
    /// Vrai uniquement sur l'image où la touche a été enfoncée.
    pub fn pressed(&self, k: KeyCode) -> bool {
        self.pressed.contains(&k)
    }
    /// Touches tenues en ce moment (diagnostic).
    /// Les mêmes entrées sans aucune touche ni clic (la souris tourne toujours la vue) :
    /// pour le jeu pendant un test des touches, où le joueur tient des touches qui ne
    /// doivent rien faire.
    pub fn silenced(&self) -> Input {
        Input {
            mouse_delta: self.mouse_delta,
            grabbed: self.grabbed,
            cursor: self.cursor,
            focused: self.focused,
            raw_seen: self.raw_seen,
            key_labels: self.key_labels.clone(),
            ..Input::default()
        }
    }

    pub fn held_keys(&self) -> Vec<KeyCode> {
        self.held.iter().copied().collect()
    }
    /// Touches enfoncées pendant cette image.
    pub fn pressed_keys(&self) -> Vec<KeyCode> {
        self.pressed.iter().copied().collect()
    }
    pub fn mouse_held(&self, b: Mouse) -> bool {
        self.mouse_held[b as usize]
    }
    /// Bouton de souris enfoncé pendant cette image, s'il y en a un.
    pub fn mouse_pressed_any(&self) -> Option<Mouse> {
        [Mouse::Left, Mouse::Right, Mouse::Middle]
            .into_iter()
            .find(|b| self.mouse_pressed[*b as usize])
    }
    pub fn mouse_pressed(&self, b: Mouse) -> bool {
        self.mouse_pressed[b as usize]
    }

    /// Un message de clavier vient d'arriver : note son retard (date de Windows contre
    /// maintenant). Un retard net veut dire que les touches arrivent au jeu après coup
    /// (file de messages encombrée, ou logiciel qui retient le clavier) : relâcher une
    /// touche n'est alors vu que plus tard. Noté au journal (quelques fois).
    fn note_lag(&mut self, what: &str) {
        self.msg_lag = message_lag_ms();
        if self.msg_lag >= 80 && self.lag_warned < 20 {
            self.lag_warned += 1;
            log::warn!(
                "clavier : message « {what} » reçu {} ms après sa date par Windows (les touches \
                 arrivent au jeu en retard)",
                self.msg_lag
            );
        }
    }

    /// Des touches arrivent-elles d'un logiciel et non d'un clavier (frappes injectées :
    /// macro, script, logiciel qui réécrit les touches) ? C'est alors lui qui décide quand
    /// une touche est relâchée, pas le clavier.
    pub fn injected_keys(&self) -> bool {
        self.injected
    }

    /// Note de quel appareil vient la touche brute en cours (une ligne au journal par
    /// appareil).
    fn note_device(&mut self, name: Option<String>) {
        let next = self.key_devices.len() + 1;
        let fresh = !self.key_devices.contains_key(&name);
        let n = *self.key_devices.entry(name.clone()).or_insert(next);
        self.last_device = n;
        if fresh {
            match &name {
                Some(d) => log::info!("clavier n° {n} : {d}"),
                None => {
                    self.injected = true;
                    log::warn!(
                        "clavier n° {n} : touches sans appareil — elles sont tapées par un \
                         logiciel (macro, script, logiciel qui réécrit le clavier), qui décide \
                         aussi du moment où elles sont relâchées"
                    );
                }
            }
        }
    }

    fn end_frame(&mut self) {
        for code in std::mem::take(&mut self.release_after_frame) {
            self.held.remove(&code);
        }
        self.pressed.clear();
        self.mouse_pressed = [false; 3];
        self.mouse_released = [false; 3];
        self.mouse_delta = (0.0, 0.0);
        self.scroll = 0.0;
        self.text.clear();
        self.fingers.clear();
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Mouse {
    Left = 0,
    Right = 1,
    Middle = 2,
}

/// Ce que le jeu doit implémenter pour être piloté par la plateforme.
pub trait GameLoop {
    fn on_ready(&mut self, window: Arc<Window>);
    fn on_resize(&mut self, width: u32, height: u32);
    /// Appelée à chaque image ; `dt` en secondes (borné à 0,1 s).
    /// Renvoie `false` pour quitter.
    fn on_frame(&mut self, window: &Window, input: &Input, dt: f32) -> bool;
    fn on_exit(&mut self);
    /// Une interface (inventaire…) a-t-elle besoin du curseur libre ?
    /// Tant que oui, la souris n'est pas capturée et les clics vont au jeu.
    fn ui_open(&self) -> bool {
        false
    }
    /// Le jeu est-il prêt à être montré ? La fenêtre reste cachée jusque-là (pas de fenêtre
    /// noire ou à moitié dessinée pendant le chargement).
    fn loaded(&self) -> bool {
        true
    }
    /// La fenêtre vient d'apparaître.
    fn on_shown(&mut self) {}
    /// (v524) iPhone : l'appli passe en arrière-plan (ses images s'arrêtent jusqu'à son retour).
    fn on_pause(&mut self) {}
    /// (v526) iPhone : les couleurs de la barre de l'écran de lancement, de gauche à droite
    /// (sRGB) : celles de la barre que le jeu dessine ensuite au même endroit. Aucune : pas de
    /// barre qui avance.
    fn splash_colors(&self) -> Vec<[u8; 3]> {
        Vec::new()
    }
    /// (v459) La croix de la fenêtre (ou Alt+F4) : `true` pour fermer tout de suite (`on_exit`,
    /// puis la fin), `false` si le jeu finit d'abord quelque chose ; il se fermera ensuite en
    /// renvoyant `false` de `on_frame`.
    fn close_requested(&mut self) -> bool {
        true
    }
}

/// (v513) iPhone : l'écran de lancement de l'appli (`ios/Lancement.storyboard`, compilé dans
/// l'appli par `ios/faire-ipa.sh`) gardé par-dessus la vue du jeu, de la fin du lancement à ses
/// premières images : sans lui, la fenêtre restait vide (noire) entre les deux. Le jeu dessine
/// dessous la même chose aux mêmes endroits, puis la barre s'y remplit.
#[cfg(target_os = "ios")]
mod ios_splash {
    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    /// La vue de l'écran de lancement posée sur celle du jeu, et son contrôleur (gardé).
    pub struct Splash {
        view: *mut AnyObject,
        controller: *mut AnyObject,
        /// Les images de la boucle depuis qu'il est là (dessinées ou non par le jeu).
        pub frames: u32,
        /// (v524) Posé à ce moment-là. (v526) Il est posé avant la préparation du rendu : le
        /// délai de `crate::splash_can_go` part de la première image de la boucle (`boucle`).
        pub shown: std::time::Instant,
        pub boucle: Option<std::time::Instant>,
    }

    // (v526) Les structures de CoreGraphics (CGFloat : f64 sur les iPhone 64 bits), mêmes champs
    // dans le même ordre, et la couleur, une structure opaque.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }
    // SAFETY : les encodages de CoreGraphics pour ces structures.
    unsafe impl Encode for CGPoint {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CGSize {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CGRect {
        const ENCODING: Encoding =
            Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
    }
    #[repr(C)]
    struct CGColor {
        _opaque: [u8; 0],
    }
    // SAFETY : `CGColorRef` est un pointeur sur la structure opaque `CGColor`.
    unsafe impl RefEncode for CGColor {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
        CGRect {
            origin: CGPoint { x, y },
            size: CGSize {
                width: w,
                height: h,
            },
        }
    }

    /// (v526) La barre qui avance dans le rail de l'écran de lancement (la vue de
    /// `ios/Lancement.storyboard` qui n'est pas l'image), comme celle que le jeu dessine ensuite
    /// au même endroit (`startup_screen` : un point du bord, `couleurs` de gauche à droite), de 0
    /// à la dernière part de `crate::SPLASH_BAR`, par ses images clés. Core Animation la fait
    /// avancer hors du fil principal : pendant que le jeu prépare son rendu, elle bouge. `false` :
    /// pas de rail, ou pas de couleurs.
    ///
    /// SAFETY : sur le fil principal, `root` une vue vivante, après la mise en place des vues.
    unsafe fn barre(root: *mut AnyObject, couleurs: &[[u8; 3]]) -> bool {
        if couleurs.is_empty() {
            return false;
        }
        let vues: *mut AnyObject = msg_send![root, subviews];
        if vues.is_null() {
            return false;
        }
        let n: usize = msg_send![vues, count];
        let mut rail: *mut AnyObject = std::ptr::null_mut();
        for i in 0..n {
            let v: *mut AnyObject = msg_send![vues, objectAtIndex: i];
            let image: Bool = msg_send![v, isKindOfClass: class!(UIImageView)];
            if !v.is_null() && !image.as_bool() {
                rail = v;
            }
        }
        if rail.is_null() {
            return false;
        }
        let b: CGRect = msg_send![rail, bounds];
        let (w, h) = (b.size.width, b.size.height);
        if w < 8.0 || h < 3.0 {
            return false;
        }
        let (iw, ih) = (w - 2.0, h - 2.0);
        let fin = crate::SPLASH_BAR[crate::SPLASH_BAR.len() - 1].1 as f64;
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: Bool::YES];
        let remplie: *mut AnyObject = msg_send![class!(CALayer), layer];
        if remplie.is_null() {
            let _: () = msg_send![class!(CATransaction), commit];
            return false;
        }
        let _: () = msg_send![remplie, setAnchorPoint: CGPoint { x: 0.0, y: 0.5 }];
        let _: () = msg_send![remplie, setPosition: CGPoint { x: 1.0, y: h / 2.0 }];
        let _: () = msg_send![remplie, setBounds: rect(0.0, 0.0, iw * fin, ih)];
        let _: () = msg_send![remplie, setMasksToBounds: Bool::YES];
        let k = couleurs.len() as f64;
        for (i, c) in couleurs.iter().enumerate() {
            let morceau: *mut AnyObject = msg_send![class!(CALayer), layer];
            if morceau.is_null() {
                continue;
            }
            let (x0, x1) = (iw * i as f64 / k, iw * (i + 1) as f64 / k);
            let _: () = msg_send![morceau, setFrame: rect(x0, 0.0, x1 - x0 + 0.5, ih)];
            let couleur: *mut AnyObject = msg_send![
                class!(UIColor),
                colorWithRed: c[0] as f64 / 255.0,
                green: c[1] as f64 / 255.0,
                blue: c[2] as f64 / 255.0,
                alpha: 1.0f64
            ];
            if couleur.is_null() {
                continue;
            }
            let cg: *mut CGColor = msg_send![couleur, CGColor];
            let _: () = msg_send![morceau, setBackgroundColor: cg];
            let _: () = msg_send![remplie, addSublayer: morceau];
        }
        let calque: *mut AnyObject = msg_send![rail, layer];
        if !calque.is_null() {
            let _: () = msg_send![calque, addSublayer: remplie];
        }
        let _: () = msg_send![class!(CATransaction), commit];
        // L'avancée : les images clés de `SPLASH_BAR` (la largeur à chacune, et sa part du temps).
        let total = crate::SPLASH_BAR[crate::SPLASH_BAR.len() - 1].0 as f64;
        let valeurs: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        let temps: *mut AnyObject = msg_send![class!(NSMutableArray), array];
        let anim: *mut AnyObject =
            msg_send![class!(CAKeyframeAnimation), animationWithKeyPath: ns(c"bounds.size.width")];
        if valeurs.is_null() || temps.is_null() || anim.is_null() {
            return true;
        }
        for &(t, v) in &crate::SPLASH_BAR {
            let largeur: *mut AnyObject =
                msg_send![class!(NSNumber), numberWithDouble: iw * v as f64];
            let quand: *mut AnyObject =
                msg_send![class!(NSNumber), numberWithDouble: t as f64 / total];
            if largeur.is_null() || quand.is_null() {
                return true;
            }
            let _: () = msg_send![valeurs, addObject: largeur];
            let _: () = msg_send![temps, addObject: quand];
        }
        let _: () = msg_send![anim, setValues: valeurs];
        let _: () = msg_send![anim, setKeyTimes: temps];
        let _: () = msg_send![anim, setDuration: total];
        let _: () = msg_send![remplie, addAnimation: anim, forKey: ns(c"barre")];
        true
    }

    /// Une chaîne d'Objective-C (gardée par le bassin de libération de la boucle de UIKit).
    unsafe fn ns(s: &std::ffi::CStr) -> *mut AnyObject {
        msg_send![class!(NSString), stringWithUTF8String: s.as_ptr()]
    }

    /// Pose l'écran de lancement sur la vue du jeu, s'il est dans l'appli (`None` sinon : l'IPA
    /// faite sans Xcode n'a que l'écran de lancement vide).
    /// (v526) Avant que le jeu ne prépare son rendu (`resumed`), avec la barre qui avance
    /// (`barre`, des `couleurs` du jeu), envoyé tout de suite à l'écran (`CATransaction flush`) :
    /// pendant ces secondes où le fil principal ne rend pas la main, l'écran montrait du noir.
    pub fn show(w: &Window, couleurs: &[[u8; 3]]) -> Option<Splash> {
        let handle = w.window_handle().ok()?;
        let RawWindowHandle::UiKit(h) = handle.as_raw() else {
            return None;
        };
        let parent = h.ui_view.as_ptr() as *mut AnyObject;
        // SAFETY : méthodes de UIKit et de Foundation appelées sur le fil principal (celui de la
        // boucle de winit), avec les types d'Apple ; chaque objet est vérifié non nul avant
        // d'être utilisé. `storyboardWithName:bundle:` lève une exception si le fichier manque :
        // sa présence est vérifiée d'abord (`pathForResource:ofType:`).
        unsafe {
            let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
            if bundle.is_null() {
                return None;
            }
            let name = ns(c"Lancement");
            let path: *mut AnyObject =
                msg_send![bundle, pathForResource: name, ofType: ns(c"storyboardc")];
            if path.is_null() {
                log::info!("iPhone : pas d'écran de lancement compilé dans l'appli");
                return None;
            }
            let board: *mut AnyObject =
                msg_send![class!(UIStoryboard), storyboardWithName: name, bundle: bundle];
            if board.is_null() {
                return None;
            }
            let controller: *mut AnyObject = msg_send![board, instantiateInitialViewController];
            if controller.is_null() {
                return None;
            }
            let controller: *mut AnyObject = msg_send![controller, retain];
            let view: *mut AnyObject = msg_send![controller, view];
            if view.is_null() {
                let _: () = msg_send![controller, release];
                return None;
            }
            let _: () = msg_send![view, setUserInteractionEnabled: Bool::NO];
            let _: () = msg_send![view, setTranslatesAutoresizingMaskIntoConstraints: Bool::NO];
            let _: () = msg_send![parent, addSubview: view];
            // Les quatre bords sur ceux de la vue du jeu (l'écran entier).
            let pins: [(*mut AnyObject, *mut AnyObject); 4] = [
                (
                    msg_send![view, leadingAnchor],
                    msg_send![parent, leadingAnchor],
                ),
                (
                    msg_send![view, trailingAnchor],
                    msg_send![parent, trailingAnchor],
                ),
                (msg_send![view, topAnchor], msg_send![parent, topAnchor]),
                (
                    msg_send![view, bottomAnchor],
                    msg_send![parent, bottomAnchor],
                ),
            ];
            for (a, b) in pins {
                if a.is_null() || b.is_null() {
                    continue;
                }
                let c: *mut AnyObject = msg_send![a, constraintEqualToAnchor: b];
                if !c.is_null() {
                    let _: () = msg_send![c, setActive: Bool::YES];
                }
            }
            // (v526) Les vues à leur place (le rail : sa taille sur cet écran), la barre, puis
            // tout à l'écran tout de suite.
            let _: () = msg_send![parent, layoutIfNeeded];
            let avance = barre(view, couleurs);
            if avance {
                if let Ok(mut d) = crate::SPLASH_BAR_START.lock() {
                    *d = Some(std::time::Instant::now());
                }
            }
            let _: () = msg_send![class!(CATransaction), flush];
            log::info!(
                "iPhone : écran de lancement posé avant la préparation du rendu ({}), gardé jusqu'aux premières images",
                if avance {
                    "sa barre avance"
                } else {
                    "sans barre qui avance"
                }
            );
            Some(Splash {
                view,
                controller,
                frames: 0,
                shown: std::time::Instant::now(),
                boucle: None,
            })
        }
    }

    /// Retire l'écran de lancement (les images du jeu sont là : `crate::splash_can_go`).
    pub fn hide(s: Splash) {
        // SAFETY : sur le fil principal ; la vue est tenue par celle du jeu et le contrôleur par
        // nous (`retain` de `show`), rendu ici une seule fois (`Splash` est consommé).
        unsafe {
            let _: () = msg_send![s.view, removeFromSuperview];
            let _: () = msg_send![s.controller, release];
        }
        let finished = crate::frames_finished();
        if finished >= 2 {
            log::info!(
                "iPhone : écran de lancement retiré après {} images de la boucle ({:.2} s, {:.2} s depuis qu'il est posé), {finished} images du jeu finies par la carte : le jeu est à l'écran",
                s.frames,
                s.boucle.map_or(0.0, |b| b.elapsed().as_secs_f32()),
                s.shown.elapsed().as_secs_f32()
            );
        } else {
            log::warn!(
                "iPhone : écran de lancement retiré après {:.0} s sans image du jeu finie par la carte ({} images de la boucle, {finished} finie(s))",
                s.shown.elapsed().as_secs_f32(),
                s.frames
            );
        }
    }
}

/// (v483) iPhone : « dans le jeu l'écran doit pas pouvoir se verrouiller » (Viendax) :
/// `[UIApplication sharedApplication].idleTimerDisabled = YES` (comme `KEEP_SCREEN_ON` sur
/// Android). iOS ne le garde que pendant que l'appli est au premier plan : posé à chaque retour
/// (`resumed`), quand UIKit tourne déjà.
#[cfg(target_os = "ios")]
fn keep_screen_on() {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    // SAFETY : méthodes de UIKit appelées sur le fil principal (celui de la boucle de winit),
    // avec les types d'Apple ; l'appli est vérifiée non nulle.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            log::warn!("iPhone : UIApplication absente, l'écran peut se verrouiller");
            return;
        }
        let _: () = msg_send![app, setIdleTimerDisabled: Bool::YES];
    }
}

/// Au plus ce temps avant de montrer la fenêtre, prête ou non.
const SHOW_AFTER: std::time::Duration = std::time::Duration::from_secs(25);

pub fn run<G: GameLoop>(title: &str, game: G) -> anyhow::Result<()> {
    // (v490) Essais : `MINELIB_BORDS=gauche,haut,droite,bas` (pixels) donne à un PC les bords
    // sûrs d'un téléphone (un iPhone 13 en paysage : 141,0,141,63), pour voir où se rangent les
    // interfaces sans appareil.
    if let Ok(v) = std::env::var("MINELIB_BORDS") {
        let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if let [l, t, r, b] = n[..] {
            set_safe_insets([l, t, r, b]);
        }
    }
    // (v490) Essais : `MINELIB_DENSITE=<pixels par dp>` donne à un PC la finesse d'un écran de
    // téléphone (2.625 pour un téléphone de 1 080 pixels de haut ; la moitié dans une fenêtre
    // moitié moins grande), pour voir les boutons tactiles à leur taille.
    if let Some(d) = std::env::var("MINELIB_DENSITE").ok().and_then(|v| v.trim().parse::<f64>().ok()) {
        set_density(d);
        DENSITY_FIXED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // (v477) Android : winit pilote l'appli reçue par `android_main` (`set_android_app`).
    #[cfg(target_os = "android")]
    let event_loop = {
        use winit::platform::android::EventLoopBuilderExtAndroid;
        let app = ANDROID_APP
            .get()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Android : appli absente (set_android_app)"))?;
        EventLoop::builder().with_android_app(app).build()?
    };
    #[cfg(not(target_os = "android"))]
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    // (v507) Relancé sans la main : pas de plein écran avant qu'elle l'ait (`FOCUS_PENDING`).
    let start = take_start();
    FOCUS_PENDING.store(
        start != Start::Focused,
        std::sync::atomic::Ordering::Relaxed,
    );
    let mut app = App {
        title: title.to_owned(),
        game,
        window: None,
        input: Input::default(),
        last: Instant::now(),
        ui_was_open: false,
        shown: false,
        created: Instant::now(),
        exited: false,
        touch: TouchControls::default(),
        pads: Pads::new(),
        keyboard_shown: false,
        paused: false,
        start,
        #[cfg(windows)]
        transitions_off: false,
        #[cfg(target_os = "ios")]
        splash: None,
    };
    // (Réglage du clavier laissé par un plantage : remis d'abord.)
    key_repeat::restore_leftover();
    event_loop.run_app(&mut app)?;
    Ok(())
}

/// (v477) Commandes tactiles (téléphone, tablette). La moitié gauche de l'écran est un
/// joystick de déplacement (le doigt se pose où il veut, pousser autour fait avancer, etc.) ;
/// la moitié droite tourne la vue au glissé et, d'une tape, tire ou casse. Tout est traduit
/// en `Input` (touches tenues, `mouse_delta`, clic) que le jeu lit déjà : rien à changer dans
/// le jeu lui-même. Le dessin du joystick et des boutons à l'écran, et les manettes,
/// viendront à côté ; ici, la commande elle-même, à part et vérifiable sans appareil.
#[derive(Default)]
pub struct TouchControls {
    /// Doigt du déplacement (moitié gauche) : identifiant et origine (où il s'est posé).
    move_finger: Option<(u64, (f64, f64))>,
    /// Doigt de la vue (moitié droite) : identifiant, dernière position, distance parcourue
    /// depuis le poser (pour distinguer une tape d'un glissé de visée).
    look_finger: Option<(u64, (f64, f64), f64)>,
    /// Touches de déplacement tenues en ce moment : avant, arrière, gauche, droite.
    move_keys: [bool; 4],
    /// Celles que le tactile a posées dans `Input::held` (pour ne relâcher que celles-là).
    applied: [bool; 4],
    /// Dans une interface : le doigt qui fait la souris (bouton gauche tenu).
    pointer: Option<u64>,
    /// Dans une interface : le second doigt, qui fait défiler (identifiant, dernière hauteur).
    scroller: Option<(u64, f64)>,
    /// (v490) Doigts posés dans la zone des gestes du système (le trait d'accueil) : rien de
    /// ce qu'ils font ne commande le jeu, jusqu'à ce qu'ils se lèvent.
    ignored: Vec<u64>,
}

/// (v477) Ce qu'un toucher fait dans une interface (menus, inventaire, tchat…) : un doigt est
/// la souris, un second fait défiler.
#[derive(Default, PartialEq, Debug)]
pub struct PointerOut {
    /// Le curseur va ici (pixels physiques).
    pub cursor: Option<(f64, f64)>,
    /// Bouton gauche enfoncé (doigt posé).
    pub press: bool,
    /// Bouton gauche relâché (doigt levé).
    pub release: bool,
    /// Défilement, en crans de molette (vers le haut positif : le contenu suit le doigt).
    pub scroll: f32,
}

/// Ce qu'un toucher produit, en plus des touches de déplacement tenues (`move_keys`).
#[derive(Default, PartialEq, Debug)]
pub struct TouchOut {
    /// À ajouter à `mouse_delta` : la rotation de la vue.
    pub look: (f64, f64),
    /// Une tape sur la moitié droite : un clic gauche (tir, cassage) pour cette image.
    pub tap: bool,
}

impl TouchControls {
    /// (v490) Ce toucher est-il celui d'un doigt posé dans la zone des gestes du système
    /// (`in_gesture_zone`) ? Alors il ne commande rien, du poser au lever.
    pub fn system_gesture(&mut self, phase: TouchPhase, id: u64, in_zone: bool) -> bool {
        match phase {
            TouchPhase::Started => {
                self.ignored.retain(|i| *i != id);
                if in_zone {
                    self.ignored.push(id);
                }
                in_zone
            }
            TouchPhase::Moved => self.ignored.contains(&id),
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let n = self.ignored.len();
                self.ignored.retain(|i| *i != id);
                n != self.ignored.len()
            }
        }
    }

    /// Zone morte du joystick : en deçà de ce rayon (pixels physiques) depuis l'origine, pas
    /// de déplacement ; au-delà, on pousse dans la direction.
    const DEADZONE: f64 = 24.0;
    /// Un doigt de la moitié droite qui a moins bougé que ça (pixels) du poser au lever est
    /// une tape (un clic), pas un glissé de visée.
    const TAP_TRAVEL: f64 = 16.0;

    /// Traite un toucher (`size` : taille de la fenêtre en pixels physiques). Met à jour les
    /// touches de déplacement tenues (`move_keys`) et renvoie la rotation de vue et la tape.
    pub fn handle(
        &mut self,
        phase: TouchPhase,
        pos: (f64, f64),
        id: u64,
        size: (f64, f64),
    ) -> TouchOut {
        let mut out = TouchOut::default();
        let left_half = pos.0 < size.0 / 2.0;
        match phase {
            TouchPhase::Started => {
                if left_half && self.move_finger.is_none() {
                    self.move_finger = Some((id, pos));
                    self.move_keys = [false; 4];
                } else if !left_half && self.look_finger.is_none() {
                    self.look_finger = Some((id, pos, 0.0));
                }
            }
            TouchPhase::Moved => {
                if let Some((fid, origin)) = self.move_finger {
                    if fid == id {
                        self.move_keys = stick_dirs(pos.0 - origin.0, pos.1 - origin.1);
                    }
                }
                if let Some((fid, last, travel)) = self.look_finger {
                    if fid == id {
                        let d = (pos.0 - last.0, pos.1 - last.1);
                        out.look = d;
                        self.look_finger = Some((id, pos, travel + d.0.abs() + d.1.abs()));
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if self.move_finger.is_some_and(|(fid, _)| fid == id) {
                    self.move_finger = None;
                    self.move_keys = [false; 4];
                }
                if let Some((fid, _, travel)) = self.look_finger {
                    if fid == id {
                        if phase == TouchPhase::Ended && travel < Self::TAP_TRAVEL {
                            out.tap = true;
                        }
                        self.look_finger = None;
                    }
                }
            }
        }
        out
    }

    /// (v490) Plus de joystick ni de doigt de vue : le jeu fait ses commandes lui-même.
    pub fn release_game(&mut self) {
        self.move_finger = None;
        self.look_finger = None;
        self.move_keys = [false; 4];
    }

    /// Pixels de glissé à deux doigts pour un cran de molette.
    const SCROLL_STEP: f64 = 40.0;

    /// (v477) Dans une interface : le premier doigt posé est la souris (curseur + bouton
    /// gauche), un second fait défiler. Les commandes de jeu (joystick, vue) cessent.
    pub fn handle_ui(&mut self, phase: TouchPhase, pos: (f64, f64), id: u64) -> PointerOut {
        let mut out = PointerOut::default();
        self.move_finger = None;
        self.look_finger = None;
        self.move_keys = [false; 4];
        match phase {
            TouchPhase::Started => {
                if self.pointer.is_none() {
                    self.pointer = Some(id);
                    out.cursor = Some(pos);
                    out.press = true;
                } else if self.scroller.is_none() {
                    self.scroller = Some((id, pos.1));
                }
            }
            TouchPhase::Moved => {
                if self.pointer == Some(id) {
                    out.cursor = Some(pos);
                }
                if let Some((sid, last_y)) = self.scroller {
                    if sid == id {
                        out.scroll = ((pos.1 - last_y) / Self::SCROLL_STEP) as f32;
                        self.scroller = Some((id, pos.1));
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if self.pointer == Some(id) {
                    self.pointer = None;
                    out.cursor = Some(pos);
                    out.release = true;
                }
                if self.scroller.is_some_and(|(sid, _)| sid == id) {
                    self.scroller = None;
                }
            }
        }
        out
    }

    /// (v477) Sortie d'une interface pendant qu'un doigt y faisait la souris : il ne la fait
    /// plus. Vrai s'il faut relâcher le bouton gauche.
    fn drop_pointer(&mut self) -> bool {
        self.scroller = None;
        self.pointer.take().is_some()
    }

    /// (v477) Pose dans `held` les touches de déplacement du joystick qui ont changé, et
    /// seulement celles-là : une touche tenue au clavier d'une tablette n'est pas relâchée par
    /// le tactile.
    fn sync_keys(&mut self, held: &mut HashSet<KeyCode>) {
        for (i, (code, on)) in self.held_move_keys().into_iter().enumerate() {
            if on != self.applied[i] {
                if on {
                    held.insert(code);
                } else {
                    held.remove(&code);
                }
                self.applied[i] = on;
            }
        }
    }

    /// Les touches de déplacement et si elles sont tenues : W/S/A/D **physiques** (c'est-à-dire
    /// ZQSD sur un clavier AZERTY), les touches de déplacement par défaut du jeu.
    fn held_move_keys(&self) -> [(KeyCode, bool); 4] {
        [
            (KeyCode::KeyW, self.move_keys[0]),
            (KeyCode::KeyS, self.move_keys[1]),
            (KeyCode::KeyA, self.move_keys[2]),
            (KeyCode::KeyD, self.move_keys[3]),
        ]
    }
}

/// Direction du joystick (avant, arrière, gauche, droite) d'après l'écart à l'origine. L'axe
/// vertical de l'écran descend : « vers le haut » (dy négatif) est « avant ».
fn stick_dirs(dx: f64, dy: f64) -> [bool; 4] {
    let z = TouchControls::DEADZONE;
    [dy < -z, dy > z, dx < -z, dx > z]
}

struct App<G: GameLoop> {
    title: String,
    game: G,
    window: Option<Arc<Window>>,
    input: Input,
    last: Instant,
    ui_was_open: bool,
    /// Fenêtre montrée (elle est créée cachée), et quand elle a été créée.
    shown: bool,
    created: Instant,
    /// (v463) `on_exit` déjà appelé (voir `finish`).
    exited: bool,
    /// (v477) Commandes tactiles (téléphone, tablette).
    touch: TouchControls,
    /// (v499) Les manettes branchées.
    pads: Pads,
    /// (v477) Clavier à l'écran ouvert (téléphone ; voir `want_text_input`).
    keyboard_shown: bool,
    /// (v482) iPhone : l'appli n'est plus active (centre de contrôle, appel, autre appli) :
    /// plus aucune image jusqu'à son retour (iOS refuse le travail du GPU en arrière-plan).
    paused: bool,
    /// (v498) Relancé par un jeu qui n'avait pas la main (`BACKGROUND_ENV`) : la fenêtre
    /// apparaît réduite, sans prendre la main ; (v503) sous Windows, là où était l'autre.
    start: Start,
    /// (v503) Les animations de la fenêtre coupées le temps de la remettre agrandie
    /// (`win_place::show`) : rendues quand elle prend la main.
    #[cfg(windows)]
    transitions_off: bool,
    /// (v513) iPhone : l'écran de lancement gardé par-dessus le jeu jusqu'à ses premières images
    /// (`ios_splash`).
    #[cfg(target_os = "ios")]
    splash: Option<ios_splash::Splash>,
}

impl<G: GameLoop> App<G> {
    /// (v463) La fin du jeu, une seule fois : fenêtre fermée, jeu qui s'arrête de lui-même, ou
    /// programme qui se termine sans passer par la fenêtre (sur Mac, ⌘Q et « Quitter » du menu
    /// de l'appli : avant, le jeu s'arrêtait sans `on_exit`, donc sans ranger ses mondes).
    fn finish(&mut self) {
        if std::mem::replace(&mut self.exited, true) {
            return;
        }
        self.input.report_presses(true);
        self.game.on_exit();
    }

    /// La fin voulue par le jeu (ou la croix) : `finish`, puis la boucle s'arrête. (v483)
    /// Sur iPhone, winit ignore `exit` (« `ControlFlow::Exit` ignored on iOS ») : la boucle
    /// continuait sans fin, écran noir, jeu rappelé à chaque tour et un avertissement par tour
    /// au journal (274 Mo en trois minutes, le 7 décembre, quand le rendu n'a pas pu démarrer).
    /// Le jeu a rangé ses affaires : le processus s'arrête lui-même.
    fn end(&mut self, event_loop: &ActiveEventLoop) {
        self.finish();
        if cfg!(target_os = "ios") {
            log::info!("iPhone : le jeu s'arrête");
            log::logger().flush();
            std::process::exit(0);
        }
        event_loop.exit();
    }

    fn set_grab(&mut self, grab: bool) {
        let Some(w) = &self.window else { return };
        // (v477) Téléphone : pas de curseur à capturer ; « capturé » veut seulement dire que la
        // vue suit le doigt (le jeu lit `mouse_delta`).
        if !MOBILE {
            if grab {
                if !grab_cursor(w) {
                    log::warn!("impossible de capturer le curseur");
                }
            } else {
                let _ = w.set_cursor_grab(CursorGrabMode::None);
                w.set_cursor_visible(true);
            }
        }
        self.input.grabbed = grab;
    }
}

/// Capture le curseur (caché) ; `false` si le système refuse.
///
/// (v387) Sous Windows : « quand la souris est capturée, qu'elle ne puisse jamais sortir de
/// la fenêtre » (il ne la voyait pas partir ; au clic, il était hors du jeu, qui la
/// relâchait). winit 0.30 y accepte `Locked`, qui retient le curseur sur le pixel où il se
/// trouve, et ne refait cette retenue qu'à l'entrée et à la sortie de la fenêtre : si elle
/// se perd (un autre logiciel, Windows, la fenêtre qui change de taille, de place ou d'écran
/// : plein écran, écran branché sur la carte qui dessine), le curseur repart, et à la sortie
/// de la fenêtre il est retenu là, dehors. Maintenant : `Confined`, curseur caché d'abord,
/// que winit retient sur le pixel du centre de la fenêtre (jamais ailleurs), refait à chaque
/// image (`about_to_wait`).
fn grab_cursor(w: &Window) -> bool {
    #[cfg(windows)]
    {
        w.set_cursor_visible(false);
        w.set_cursor_grab(CursorGrabMode::Confined).is_ok()
    }
    // `Locked` n'existe pas partout (X11) : on se rabat sur `Confined`.
    #[cfg(not(windows))]
    {
        let ok = w
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined))
            .is_ok();
        w.set_cursor_visible(false);
        ok
    }
}

/// (v407) Le logo du jeu sur sa fenêtre : barre de titre, barre des tâches de Windows,
/// Alt+Tab. C'est l'icône de l'exécutable (ressource 1, `assets/logo/minelib.ico`), prise à
/// la taille exacte pour l'échelle de l'écran (16, 20, 24, 30, 32… px : pas d'icône floue). Un
/// exécutable sans icône garde celle de Windows. (v445) La barre des tâches de Windows 11
/// montre ses icônes à 24 px × l'échelle (30 px à 125 %) : l'icône lui est donnée à cette
/// taille, que le `.ico` a (avant : 32 × l'échelle, réduite par Windows, donc floue).
#[cfg(windows)]
fn set_exe_icon(w: &Window) {
    use winit::platform::windows::{IconExtWindows, WindowExtWindows};
    let at = |base: f64| {
        let n = (base * w.scale_factor()).round().max(base) as u32;
        Some(winit::dpi::PhysicalSize::new(n, n))
    };
    if let Ok(icon) = winit::window::Icon::from_resource(1, at(16.0)) {
        w.set_window_icon(Some(icon));
    }
    if let Ok(icon) = winit::window::Icon::from_resource(1, at(24.0)) {
        w.set_taskbar_icon(Some(icon));
    }
}

impl<G: GameLoop> ApplicationHandler for App<G> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // (v483) iPhone : l'écran ne se verrouille pas tout seul pendant le jeu.
        #[cfg(target_os = "ios")]
        keep_screen_on();
        if let Some(w) = &self.window {
            // (v482) iPhone : l'appli redevient active, les images reprennent (sans compter
            // le temps passé en pause).
            if std::mem::replace(&mut self.paused, false) {
                log::info!("iPhone : appli de nouveau active, les images reprennent");
                event_loop.set_control_flow(ControlFlow::Poll);
                self.last = Instant::now();
                w.request_redraw();
            }
            return;
        }
        // (v251) Essais : MINELIB_TAILLE=<largeur>x<hauteur> (sinon 1280 × 720).
        let (w, h) = std::env::var("MINELIB_TAILLE")
            .ok()
            .and_then(|v| {
                let (w, h) = v.trim().split_once('x')?;
                Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?))
            })
            .filter(|&(w, h)| w >= 320.0 && h >= 200.0)
            .unwrap_or((1280.0, 720.0));
        // (v501) Plus de `with_active(false)` pour un jeu relancé en arrière-plan (v498) : winit
        // montrait alors la fenêtre, à chaque changement de ses réglages, par `SW_SHOWNOACTIVATE`,
        // qui remet en grand une fenêtre réduite. Elle apparaît réduite sans prendre la main par
        // `show_minimized_without_focus`.
        let attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_visible(false);
        // (v484) Téléphone : la fenêtre est l'écran entier. Sur iPhone, winit prenait la taille
        // demandée telle quelle, en points : une fenêtre de 1280 × 720 points sur un écran de
        // 844 × 390 (iPhone 13), l'interface centrée dans la fenêtre, donc coupée à droite et en
        // bas (capture de Viendax, 7 décembre, v483). Android l'ignorait déjà.
        let attrs = if MOBILE {
            attrs
        } else {
            attrs.with_inner_size(winit::dpi::LogicalSize::new(w, h))
        };
        // (v482) iPhone : en paysage seulement (comme Android), sans barre d'état ; un glissé
        // depuis un bord de l'écran (accueil, centre de contrôle, notifications) en demande un
        // deuxième, pour ne pas quitter le jeu en jouant. (v483) « la barre Apple pour partir du
        // jeu doit avoir l'option plus difficile en deux glissements, un peu comme les jeux type
        // Clash of Clans » (Viendax) : le trait d'accueil reste affiché. Caché, iOS ne
        // demandait plus qu'un seul glissé pour quitter : les deux réglages ne vont pas
        // ensemble.
        #[cfg(target_os = "ios")]
        let attrs = {
            use winit::platform::ios::{ScreenEdge, ValidOrientations, WindowAttributesExtIOS};
            attrs
                .with_valid_orientations(ValidOrientations::Landscape)
                .with_prefers_status_bar_hidden(true)
                .with_preferred_screen_edges_deferring_system_gestures(ScreenEdge::ALL)
        };
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("création de la fenêtre"),
        );
        #[cfg(windows)]
        set_exe_icon(&window);
        // (v503) Le numéro de la fenêtre (`relaunch_background`) ; relancé sans la main, la
        // fenêtre encore cachée prend la place de l'autre (`win_place::hidden`).
        #[cfg(windows)]
        {
            win_place::remember(&window);
            if let Start::Placed(place) = self.start {
                win_place::hidden(&window, &place);
            }
        }
        // (v484) Ce que l'iPhone donne : de quoi comprendre une image mal placée.
        #[cfg(target_os = "ios")]
        {
            let (full, safe) = (window.outer_size(), window.inner_size());
            log::info!(
                "iPhone : écran de {} × {} pixels (échelle {}), zone sûre {} × {}",
                full.width,
                full.height,
                window.scale_factor(),
                safe.width,
                safe.height
            );
            ios_edges(&window);
        }
        if let Some(f) = filter_keys() {
            log::warn!("clavier : {f}");
        }
        // (v513) iPhone : l'écran de lancement reste par-dessus jusqu'aux premières images.
        // (v526) Posé avant la préparation du rendu (`on_ready` : plusieurs secondes sur ce fil,
        // sans rien dessiner), et envoyé à l'écran tout de suite, avec sa barre qui avance :
        // « le chargement ne démarre pas tout de suite et il y a un moment où l'écran devient
        // noir » (Viendax, 13 décembre).
        #[cfg(target_os = "ios")]
        {
            self.splash = ios_splash::show(&window, &self.game.splash_colors());
        }
        self.game.on_ready(window.clone());
        window.request_redraw();
        self.window = Some(window);
        self.last = Instant::now();
        self.created = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                // (v460) La croix ne ferme que si le jeu est prêt (il range ses mondes avant).
                // (v463) `finish` (une seule fois : report_presses + on_exit) est partagé avec
                // ⌘Q (`exiting`) et l'arrêt interne (`about_to_wait`).
                if self.game.close_requested() {
                    self.end(event_loop);
                }
            }
            WindowEvent::Resized(size) => {
                // (v490) iPhone : les bords sûrs suivent l'écran (tourné d'un côté ou de l'autre).
                #[cfg(target_os = "ios")]
                if let Some(w) = &self.window {
                    ios_edges(w);
                }
                // (v490) La finesse de l'écran, pour la taille des boutons tactiles.
                // (Sur PC, l'échelle de Windows compte en 1/96 de pouce : 0,8 fois l'échelle
                // donne des boutons de la taille de ceux d'un téléphone, à peu près.)
                if let Some(w) = &self.window {
                    set_density(w.scale_factor() * if MOBILE { 1.0 } else { 0.8 });
                }
                self.game.on_resize(size.width, size.height)
            }
            WindowEvent::Focused(true) => {
                // (v215) Au journal : à rapprocher de ce que le joueur entend ou voit quand
                // il quitte le jeu et y revient.
                log::info!("fenêtre : au premier plan");
                self.input.focused = true;
                WINDOW_FOCUSED.store(true, std::sync::atomic::Ordering::Relaxed);
                // (v507) Elle a la main : le plein écran peut revenir.
                FOCUS_PENDING.store(false, std::sync::atomic::Ordering::Relaxed);
                // (v503) Les animations de la fenêtre, coupées pour la remettre agrandie.
                #[cfg(windows)]
                if std::mem::take(&mut self.transitions_off) {
                    if let Some(w) = &self.window {
                        win_place::transitions(w, true);
                    }
                }
            }
            WindowEvent::Focused(false) => {
                log::info!("fenêtre : plus au premier plan");
                self.input.focused = false;
                WINDOW_FOCUSED.store(false, std::sync::atomic::Ordering::Relaxed);
                self.input.held.clear();
                self.input.raw_down.clear();
                self.input.raw_released.clear();
                self.input.release_after_frame.clear();
                self.input.early_press.clear();
                self.input.mouse_held = [false; 3];
                self.set_grab(false);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.input.note_lag("touche");
                // (Même une touche inconnue prend les répétitions pour elle.)
                if event.state == ElementState::Pressed && !event.repeat {
                    self.input.last_press = Some(Instant::now());
                }
                let PhysicalKey::Code(code) = event.physical_key else {
                    // (v482) iPhone : le clavier à l'écran envoie chaque caractère tapé sans
                    // touche physique (le texte seul), et sa touche « Retour » comme le
                    // caractère "\n". Le texte va aux champs comme celui d'un clavier, et
                    // « Retour » vaut Entrée pour cette image. Avant, tout était ignoré ici :
                    // rien ne s'écrivait.
                    if let (ElementState::Pressed, Some(t)) = (event.state, &event.text) {
                        self.input.soft_text(t);
                        return;
                    }
                    // (v490) Android : le bouton (ou le geste) « Retour » du téléphone vaut
                    // Échap, comme dans toutes les applis : il ferme le tchat, l'inventaire ou
                    // un menu, sinon il ouvre la pause. Avant, il ne faisait rien dans le jeu.
                    if MOBILE
                        && event.logical_key
                            == winit::keyboard::Key::Named(winit::keyboard::NamedKey::BrowserBack)
                    {
                        if event.state == ElementState::Pressed && !event.repeat {
                            self.input.tap(KeyCode::Escape);
                        }
                        return;
                    }
                    // Le relâchement de ces caractères : rien à en faire (pas au journal, il
                    // y en a un par lettre tapée).
                    if MOBILE {
                        return;
                    }
                    log::info!(
                        "touche sans code reconnu : {:?} ({:?})",
                        event.physical_key,
                        event.state
                    );
                    return;
                };
                match event.state {
                    ElementState::Pressed => {
                        // (v250) Ctrl + touche est un raccourci, pas du texte : winit donne
                        // quand même la lettre (« v » pour Ctrl+V), qui s'écrivait avant ce
                        // qu'on collait. Alt Gr (Ctrl + Alt pour Windows) tape bien du texte
                        // (« @ », « € »…).
                        if let (Some(t), false) = (&event.text, raccourci(&self.input.held)) {
                            self.input
                                .text
                                .extend(t.chars().filter(|c| !c.is_control()));
                        }
                        // Un appui déjà annoncé par le clavier lui-même ou par l'état du
                        // système n'est pas annoncé une deuxième fois (une touche qui ouvre
                        // et ferme un menu ne doit pas basculer deux fois).
                        if !event.repeat && !self.input.early_press.contains_key(&code) {
                            self.input.pressed.insert(code);
                        }
                        if let winit::keyboard::Key::Character(c) = &event.logical_key {
                            let label = c.to_uppercase();
                            if !label.trim().is_empty() {
                                self.input.key_labels.insert(code, label);
                            }
                        }
                        // Les répétitions automatiques (touche gardée longtemps) ne
                        // remettent pas une touche que le système dit relâchée : en
                        // retard dans la file, elles faisaient continuer d'avancer.
                        // Exception : Windows croit la touche encore enfoncée depuis la
                        // fois d'avant (son relâchement a été avalé par un logiciel), donc
                        // ce nouvel appui lui paraît une répétition ; le clavier, lui, dit
                        // qu'elle vient d'être enfoncée : c'est un vrai appui.
                        if event.repeat {
                            let r = self
                                .input
                                .repeats
                                .entry(code)
                                .or_insert((0, Instant::now()));
                            *r = (r.0 + 1, Instant::now());
                        }
                        // Relâchée à tort (les répétitions avaient seulement du retard) :
                        // elle est toujours enfoncée, on la remet.
                        if event.repeat && self.input.soft.remove(&code) {
                            self.input.held.insert(code);
                        }
                        // Déjà vue par le clavier lui-même ou par l'état du système : ce
                        // message confirme l'appui (son retard est noté).
                        let held = self.input.held.contains(&code);
                        if held && !event.repeat {
                            self.input.confirm_press(code);
                        } else if held {
                            // Windows l'a vue, mais en répétition : pas de retard à noter.
                            self.input.early_press.remove(&code);
                        }
                        // Un appui que Windows donne pour une répétition (il croyait la
                        // touche encore enfoncée) est un vrai appui si la touche l'est
                        // vraiment : d'après le clavier, ou d'après l'état du système. Une
                        // répétition en retard d'une touche déjà relâchée, elle, ne remet
                        // rien (elle faisait continuer d'avancer).
                        let fresh = !held
                            && (!event.repeat
                                || self.input.raw_down.contains(&code)
                                || key_down_now(code));
                        if fresh {
                            if event.repeat {
                                self.input.press_stats.as_repeat += 1;
                            }
                            self.input.press_now(code, "message de Windows");
                        }
                        if code == KeyCode::Escape {
                            self.set_grab(false);
                        }
                    }
                    ElementState::Released => {
                        self.input.early_press.remove(&code);
                        if self.input.release_now(code) {
                            self.input.note_release(code, "message de Windows");
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let idx = match button {
                    MouseButton::Left => 0,
                    MouseButton::Right => 1,
                    MouseButton::Middle => 2,
                    _ => return,
                };
                let down = state == ElementState::Pressed;
                if down && !self.input.grabbed && !self.game.ui_open() {
                    // Premier clic : capture la souris sans déclencher d'action.
                    self.set_grab(true);
                    return;
                }
                if down {
                    self.input.mouse_pressed[idx] = true;
                    self.input.press_cursor[idx] = self.input.cursor;
                } else if self.input.mouse_held[idx] {
                    self.input.mouse_released[idx] = true;
                }
                self.input.mouse_held[idx] = down;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.input.cursor = Some((position.x as f32, position.y as f32));
            }
            WindowEvent::CursorLeft { .. } => self.input.cursor = None,
            WindowEvent::MouseWheel { delta, .. } => {
                self.input.scroll += match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
                };
            }
            // (v477) Toucher (téléphone, tablette) → `Input`, par `TouchControls` : moitié
            // gauche = joystick de déplacement (touches tenues), moitié droite = vue au glissé
            // (`mouse_delta`) et clic gauche d'une tape.
            // Seulement sur téléphone : sur PC, Windows fait déjà d'un toucher un clic.
            WindowEvent::Touch(Touch {
                phase, location, id, ..
            }) if MOBILE => {
                let pos = (location.x, location.y);
                let left = Mouse::Left as usize;
                // (v490) Un doigt posé sur le trait d'accueil (tout en bas, au milieu) attrape
                // la barre du système pour quitter l'appli : il ne tourne pas la vue, ne clique
                // rien.
                let ecran = self
                    .window
                    .as_ref()
                    .map(|w| {
                        let s = surface_size(w);
                        (s.width.max(1) as f64, s.height.max(1) as f64)
                    })
                    .unwrap_or((1.0, 1.0));
                if self.touch.system_gesture(phase, id, in_gesture_zone(pos, ecran)) {
                    return;
                }
                // (v490) Les doigts tels quels, pour les commandes tactiles du jeu.
                self.input.fingers.push(Finger {
                    id,
                    phase: match phase {
                        TouchPhase::Started => FingerPhase::Down,
                        TouchPhase::Moved => FingerPhase::Move,
                        TouchPhase::Ended => FingerPhase::Up,
                        TouchPhase::Cancelled => FingerPhase::Cancel,
                    },
                    pos: (pos.0 as f32, pos.1 as f32),
                });
                if self.game.ui_open() {
                    // Interface : un doigt est la souris, un second fait défiler.
                    let out = self.touch.handle_ui(phase, pos, id);
                    self.touch.sync_keys(&mut self.input.held);
                    if let Some((x, y)) = out.cursor {
                        self.input.cursor = Some((x as f32, y as f32));
                    }
                    if out.press {
                        self.input.mouse_held[left] = true;
                        self.input.mouse_pressed[left] = true;
                        self.input.press_cursor[left] = self.input.cursor;
                    }
                    if out.release {
                        self.input.mouse_held[left] = false;
                        self.input.mouse_released[left] = true;
                    }
                    self.input.scroll += out.scroll;
                } else {
                    if self.touch.drop_pointer() {
                        self.input.mouse_held[left] = false;
                    }
                    // Premier toucher après une perte de la main (autre appli, notification) :
                    // la vue suit de nouveau le doigt, comme le premier clic sur PC.
                    if phase == TouchPhase::Started && !self.input.grabbed {
                        self.set_grab(true);
                    }
                    let size = self
                        .window
                        .as_ref()
                        .map(|w| {
                            let s = surface_size(w);
                            (s.width.max(1) as f64, s.height.max(1) as f64)
                        })
                        .unwrap_or((1.0, 1.0));
                    // (v490) Le jeu fait ses commandes tactiles lui-même (`set_game_touch`) : rien
                    // n'est traduit ici, et ce que l'ancienne traduction tenait est relâché.
                    if GAME_TOUCH.load(std::sync::atomic::Ordering::Relaxed) {
                        self.touch.release_game();
                        self.touch.sync_keys(&mut self.input.held);
                        return;
                    }
                    let out = self.touch.handle(phase, pos, id, size);
                    self.touch.sync_keys(&mut self.input.held);
                    self.input.mouse_delta.0 += out.look.0;
                    self.input.mouse_delta.1 += out.look.1;
                    if out.tap {
                        self.input.mouse_pressed[left] = true;
                    }
                }
            }
            // (v490) « La compatibilité manette et tactile doit être la même et être dispo aussi
            // sur PC » (Viendax, 12 décembre) : sur un écran tactile de PC, les doigts vont aux
            // commandes tactiles du jeu, comme sur téléphone. Dans les interfaces, rien ne
            // change : Windows y fait déjà d'un toucher un clic.
            WindowEvent::Touch(Touch {
                phase, location, id, ..
            }) => {
                self.input.fingers.push(Finger {
                    id,
                    phase: match phase {
                        TouchPhase::Started => FingerPhase::Down,
                        TouchPhase::Moved => FingerPhase::Move,
                        TouchPhase::Ended => FingerPhase::Up,
                        TouchPhase::Cancelled => FingerPhase::Cancel,
                    },
                    pos: (location.x as f32, location.y as f32),
                });
            }
            // Les images ne passent plus par le message de dessin de Windows (WM_PAINT, traité
            // en dernier et regroupé) : voir `about_to_wait`.
            WindowEvent::RedrawRequested => {}
            _ => {}
        }
    }

    /// Tous les événements en attente sont traités : on calcule et affiche l'image tout de
    /// suite, en boucle, sans attendre de message de Windows (plus de FPS, moins de latence).
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // (v482) iPhone : appli inactive, rien à dessiner (voir `suspended`).
        if self.paused {
            return;
        }
        release_stale_keys(&mut self.input);
        self.input.release_silent_keys();
        // La fenêtre a-t-elle le clavier ? (aussi lu ici : le message de prise du clavier
        // peut manquer au premier affichage de la fenêtre).
        if let Some(w) = &self.window {
            self.input.focused = w.has_focus();
            // (v387) Sous Windows, le curseur capturé est remis sur le centre de la fenêtre à
            // chaque image (voir `grab_cursor`) : winit ne touche à Windows que si la retenue
            // s'est perdue ou si le centre a bougé (quelques microsecondes sinon).
            #[cfg(windows)]
            {
                if self.input.grabbed && self.input.focused {
                    let _ = w.set_cursor_grab(CursorGrabMode::Confined);
                }
            }
        }
        catch_missed_presses(&mut self.input);
        self.input.report_presses(false);
        // (v490) Ce que le clavier à l'écran a tapé hors de la fenêtre (Android).
        if MOBILE {
            let tape = SOFT_TEXT.lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default();
            if !tape.is_empty() {
                self.input.soft_text(&tape);
            }
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f32().min(0.1);
        self.last = now;
        let Some(w) = self.window.clone() else { return };
        // (v499) La manette dont on se sert, à cette image. Une autre fenêtre devant le jeu : la
        // manette y est vue au repos (elle joue peut-être à autre chose).
        let devant = self.input.focused || self.pads.is_test();
        self.input.pad = self
            .pads
            .poll()
            .map(|p| if devant { p } else { p.rest() });
        let keep_running = self.game.on_frame(&w, &self.input, dt);
        // (v513) iPhone : l'écran de lancement gardé par-dessus s'en va quand le jeu est à
        // l'écran dessous (il y dessine la même chose, `startup_screen`).
        // (v524) Quand la carte a fini deux images du jeu (`splash_can_go`), et plus à la
        // troisième image de la boucle : une image peut ne rien dessiner (l'image de la fenêtre
        // refusée, pendant que l'écran se met en paysage), et l'écran restait noir entre les
        // deux (« j'ai eu un écran noir au milieu », Viendax, 13 décembre).
        #[cfg(target_os = "ios")]
        if let Some(sp) = &mut self.splash {
            sp.frames += 1;
            // (v526) Le délai part de la première image de la boucle : l'écran est posé avant la
            // préparation du rendu, qui peut durer.
            let boucle = *sp.boucle.get_or_insert_with(Instant::now);
            if splash_can_go(frames_finished(), boucle.elapsed().as_secs_f32()) {
                if let Some(sp) = self.splash.take() {
                    ios_splash::hide(sp);
                }
            }
        }
        // (v484) Téléphone : le joueur ferme le clavier à l'écran (voir `keyboard_closed_after`).
        // (v526) Quand le doigt se relève, plus quand il se pose : « quand je sors du clavier en
        // appuyant sur un bouton, ça annule l'appui et ça sort pas du clavier, ça doit être
        // l'inverse » (Viendax, 13 décembre, sur l'iPhone). Fermé dès le doigt posé, le clavier
        // partait et l'interface, remontée au-dessus de lui, redescendait sous le doigt : relevé
        // ailleurs que sur le bouton, l'appui ne comptait plus (`regles-des-boutons`), et souvent
        // sur le champ de texte, qui rouvrait le clavier. Le bouton reçoit maintenant son appui
        // à sa place, puis le clavier se ferme.
        if MOBILE {
            use std::sync::atomic::Ordering::Relaxed;
            let closed = keyboard_closed_after(
                KEYBOARD_CLOSED.load(Relaxed),
                FIELD_FOCUSED.swap(false, Relaxed),
                FIELD_TAPPED.swap(false, Relaxed),
                self.keyboard_shown,
                self.input.mouse_released(Mouse::Left),
                self.input.pressed(KeyCode::Enter),
            );
            KEYBOARD_CLOSED.store(closed, Relaxed);
        }
        self.input.end_frame();
        // (v477) Téléphone : le clavier à l'écran suit les champs de texte (`want_text_input`,
        // appelé par le jeu pendant l'image qui vient d'être dessinée).
        if MOBILE {
            let want = TEXT_WANTED.swap(false, std::sync::atomic::Ordering::Relaxed);
            if want != self.keyboard_shown {
                match KEYBOARD_HOOK.get() {
                    Some(f) => f(want),
                    None => w.set_ime_allowed(want),
                }
                self.keyboard_shown = want;
                KEYBOARD_OPEN.store(want, std::sync::atomic::Ordering::Relaxed);
            }
            if let Ok(mut k) = KEYBOARD_INSET.lock() {
                k.1 = surface_size(&w).height as f32;
            }
        }
        // Chargé (ou trop long) : la fenêtre apparaît, déjà dessinée.
        if !self.shown && (self.game.loaded() || self.created.elapsed() > SHOW_AFTER) {
            self.shown = true;
            // Au centre de l'écran, sauf en plein écran (déjà posé sur l'écran), sur téléphone
            // (la fenêtre est l'écran) et (v503) quand elle reprend la place de l'autre.
            if !MOBILE && w.fullscreen().is_none() && !matches!(self.start, Start::Placed(_)) {
                center(&w);
            }
            match self.start {
                Start::Focused => {
                    w.set_visible(true);
                    w.focus_window();
                }
                Start::Minimized => {
                    // (v498) Le jeu d'avant n'avait pas la main : réduit, sans passer devant ;
                    // (v501) tout de suite réduit, jamais montré d'abord en grand.
                    log::info!("fenêtre : relancé en arrière-plan, ouverte réduite");
                    show_minimized_without_focus(&w);
                }
                Start::Placed(place) => {
                    // (v503) Là où était l'autre : visible derrière les mêmes fenêtres, ou
                    // réduite ; sans prendre la main.
                    #[cfg(windows)]
                    {
                        self.transitions_off = win_place::show(&w, &place);
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = place;
                        show_minimized_without_focus(&w);
                    }
                }
            }
            self.game.on_shown();
        }
        // Ouverture / fermeture d'une interface : libère ou recapture la souris.
        let open = self.game.ui_open();
        if open && self.input.grabbed {
            self.set_grab(false);
        } else if !open && self.ui_was_open {
            self.set_grab(true);
        }
        self.ui_was_open = open;
        if !keep_running {
            self.end(event_loop);
        }
    }

    /// (v463) La boucle se termine, quelle qu'en soit la raison (sur Mac : ⌘Q) : le jeu range
    /// ses affaires s'il ne l'a pas déjà fait.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        self.finish();
    }

    /// (v477) Android : l'appli passe en arrière-plan (autre appli, écran verrouillé). Android
    /// détruit alors la surface où l'on dessine ; tant que le rendu ne sait pas la refaire, le
    /// jeu range ses mondes et se ferme proprement (comme à la croix) — au retour, il repart
    /// d'un lancement neuf. (v482) iPhone : appelé dès que l'appli cesse d'être active (centre
    /// de contrôle tiré, appel, autre appli) ; la surface reste là, mais iOS refuse le travail
    /// du GPU en arrière-plan : plus d'images jusqu'au retour (`resumed`), le jeu continue
    /// tout le reste. Ailleurs rien ne change (PC : jamais appelé).
    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        if cfg!(target_os = "android") {
            log::info!("Android : appli en arrière-plan, le jeu range ses mondes et se ferme");
            self.finish();
            event_loop.exit();
        } else if cfg!(target_os = "ios") && !self.paused {
            log::info!("iPhone : appli inactive, les images s'arrêtent jusqu'à son retour");
            self.game.on_pause();
            self.paused = true;
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        match event {
            DeviceEvent::MouseMotion { delta } => {
                if self.input.grabbed {
                    self.input.mouse_delta.0 += delta.0;
                    self.input.mouse_delta.1 += delta.1;
                }
            }
            // Le clavier lui-même : son relâchement fait foi, même si le message de
            // Windows n'arrive jamais (touche qui « reste enfoncée » et fait continuer
            // d'avancer).
            DeviceEvent::Key(raw) => {
                self.input.note_lag("clavier brut");
                self.input.note_device(device_name(&id));
                let PhysicalKey::Code(code) = raw.physical_key else {
                    return;
                };
                match raw.state {
                    ElementState::Pressed => {
                        if !self.input.raw_seen {
                            self.input.raw_seen = true;
                            log::info!("clavier : la saisie brute arrive");
                        }
                        self.input.raw_down.insert(code);
                        // Le clavier lui-même dit la touche enfoncée, et Windows aussi (son
                        // état des touches) : appui pris tout de suite, sans attendre son
                        // message (qui peut arriver en retard, ou pas du tout). Sans l'accord
                        // de Windows, rien : un logiciel qui change les touches (remappage)
                        // a pu avaler celle-ci, son message dira la bonne.
                        if self.input.focused
                            && !self.input.held.contains(&code)
                            && key_down_now(code)
                        {
                            self.input.press_now(code, "clavier (saisie brute)");
                        }
                    }
                    ElementState::Released => {
                        self.input.raw_down.remove(&code);
                        if self.input.release_now(code) {
                            self.input.note_release(code, "clavier (saisie brute)");
                            self.input.raw_released.push((code, Instant::now()));
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// (v498) Ce jeu a-t-il été relancé par un jeu qui n'avait pas la main (`BACKGROUND_ENV`) ? La
/// variable est lue une fois puis retirée : une relance suivante ne la donne que si elle aussi
/// part d'un jeu sans la main.
fn take_start() -> Start {
    let Some(v) = std::env::var_os(BACKGROUND_ENV) else {
        return Start::Focused;
    };
    std::env::remove_var(BACKGROUND_ENV);
    // (v503) Sous Windows, où était la fenêtre (`Place`).
    match v.to_str().and_then(parse_background) {
        Some(place) => Start::Placed(place),
        None => Start::Minimized,
    }
}

/// (v498) La fenêtre réduite, sans prendre la main ni passer devant ; (v501) « elle démarre puis
/// elle se minimise : tu peux pas la démarrer directement minimisée ? » (Viendax, 12 décembre,
/// 19 h 04, la fenêtre après une relance automatique) : la fenêtre encore cachée apparaît
/// directement réduite. Windows : `SW_SHOWMINNOACTIVE` sur la fenêtre cachée (comme un raccourci
/// « Exécuter : réduite »), puis winit mis d'accord sans rien bouger : réduite par la commande
/// « Réduire » du menu système (`WM_SYSCOMMAND`, `SC_MINIMIZE`, que winit suit ; sur une fenêtre
/// déjà réduite, elle ne fait rien), visible par `set_visible` (`SW_SHOW`, sans effet sur une
/// fenêtre déjà visible). Ailleurs : visible puis réduite.
fn show_minimized_without_focus(w: &Window) {
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = h.as_raw() {
                use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
                use windows::Win32::UI::WindowsAndMessaging::{
                    IsIconic, SendMessageW, ShowWindow, SC_MINIMIZE, SW_SHOWMINNOACTIVE,
                    WM_SYSCOMMAND,
                };
                let hwnd = HWND(h.hwnd.get() as *mut core::ffi::c_void);
                // SAFETY: la fenêtre du jeu, vivante (on la tient), sur le fil de sa boucle.
                let iconic = unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
                    IsIconic(hwnd).as_bool()
                };
                if iconic {
                    // SAFETY: comme au-dessus ; le message que Windows envoie lui-même quand on
                    // réduit une fenêtre par sa barre de titre.
                    unsafe {
                        SendMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
                    }
                    w.set_visible(true);
                    return;
                }
            }
        }
    }
    w.set_visible(true);
    w.set_minimized(true);
}

/// (v503) La place de la fenêtre du jeu sous Windows, pour un jeu qui se relance sans avoir la
/// main (`Place`) : lue par le jeu qui part (`of_game_window`), reprise par celui qui arrive
/// (`hidden` à la création de sa fenêtre, `show` quand elle apparaît). « Si il était pas en focus,
/// le fais pas passer devant ; si tu peux pas le remettre où il était, derrière, démarre-le en
/// minimisé » (Viendax, 12 décembre, 17 h 40) ; « le jeu s'est ouvert minimisé alors qu'il était
/// pas minimisé ni derrière une autre fenêtre » (19 h 47).
#[cfg(windows)]
mod win_place {
    use super::Place;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED,
        DWMWA_TRANSITIONS_FORCEDISABLED,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowPlacement, GetWindowRect,
        IsIconic, IsWindow, IsWindowVisible, IsZoomed, SendMessageW, SetWindowPlacement,
        SetWindowPos, ShowWindow, GWL_EXSTYLE, GWL_STYLE, GW_HWNDPREV, HWND_TOP, SC_MINIMIZE,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWMINNOACTIVE,
        SW_SHOWNOACTIVATE, WINDOWPLACEMENT, WINDOWPLACEMENT_FLAGS, WM_SYSCOMMAND,
        WPF_RESTORETOMAXIMIZED, WS_CAPTION, WS_EX_TOPMOST,
    };
    use winit::window::Window;

    // SAFETY (pour tous les `unsafe` de ce module) : des fonctions de Windows appelées sur des
    // numéros de fenêtres, la nôtre (vivante : on la tient) ou d'autres vérifiées juste avant
    // (`IsWindow`) ; une fenêtre fermée entre-temps les fait seulement échouer.

    /// La fenêtre du jeu, notée à sa création (`remember`).
    static GAME_WINDOW: AtomicIsize = AtomicIsize::new(0);

    fn hwnd_of(w: &Window) -> Option<HWND> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut core::ffi::c_void)),
            _ => None,
        }
    }

    pub(super) fn remember(w: &Window) {
        if let Some(h) = hwnd_of(w) {
            GAME_WINDOW.store(h.0 as isize, Ordering::Relaxed);
        }
    }

    /// Une fenêtre « toujours devant » (au-dessus de toutes les autres).
    fn topmost(h: HWND) -> bool {
        unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
    }

    /// Une fenêtre d'un autre bureau virtuel (ou mise de côté par Windows) : pas vue.
    fn cloaked(h: HWND) -> bool {
        let mut c = 0u32;
        unsafe {
            DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED,
                &mut c as *mut u32 as *mut core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            )
        }
        .is_ok()
            && c != 0
    }

    /// Une fenêtre que l'on voit, dans la même couche que celle du jeu.
    fn seen(h: HWND) -> bool {
        let shown = unsafe { IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() };
        shown && !topmost(h) && !cloaked(h)
    }

    /// La fenêtre que l'on voit juste au-dessus de `hwnd` (0 : aucune). Les fenêtres « toujours
    /// devant » sont au-dessus de toutes les autres : la recherche s'arrête à la première.
    fn above(hwnd: HWND) -> isize {
        let mut h = hwnd;
        for _ in 0..100_000 {
            match unsafe { GetWindow(h, GW_HWNDPREV) } {
                Ok(p) if !p.0.is_null() => {
                    if topmost(p) {
                        return 0;
                    }
                    if seen(p) {
                        return p.0 as isize;
                    }
                    h = p;
                }
                _ => return 0,
            }
        }
        0
    }

    /// Où est la fenêtre du jeu (`relaunch_background`).
    pub(super) fn of_game_window() -> Option<Place> {
        let hwnd = HWND(GAME_WINDOW.load(Ordering::Relaxed) as *mut core::ffi::c_void);
        if hwnd.0.is_null() || !unsafe { IsWindow(hwnd) }.as_bool() {
            return None;
        }
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe { GetWindowPlacement(hwnd, &mut wp) }.ok()?;
        let iconic = unsafe { IsIconic(hwnd) }.as_bool();
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool() && !iconic;
        let r = wp.rcNormalPosition;
        // (v507) En plein écran, la fenêtre du jeu n'a plus de barre de titre (winit) ; son
        // rectangle est alors celui de l'écran.
        let full = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CAPTION.0 == 0;
        Some(Place {
            visible,
            rect: (r.left, r.top, r.right, r.bottom),
            max: if iconic {
                wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0
            } else {
                unsafe { IsZoomed(hwnd) }.as_bool()
            },
            full,
            above: if visible { above(hwnd) } else { 0 },
        })
    }

    /// (v507) La place, avec le rectangle que la fenêtre a pris (`hidden`) : en plein écran, sa
    /// taille au centre de l'écran, pas l'écran.
    fn own_rect(hwnd: HWND, place: &Place) -> Place {
        if !place.full {
            return *place;
        }
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        match unsafe { GetWindowPlacement(hwnd, &mut wp) } {
            Ok(()) => {
                let r = wp.rcNormalPosition;
                Place {
                    rect: (r.left, r.top, r.right, r.bottom),
                    ..*place
                }
            }
            Err(_) => *place,
        }
    }

    fn placement(place: &Place, show: u32, flags: WINDOWPLACEMENT_FLAGS) -> WINDOWPLACEMENT {
        let (left, top, right, bottom) = place.rect;
        WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            flags,
            showCmd: show,
            rcNormalPosition: RECT {
                left,
                top,
                right,
                bottom,
            },
            ..Default::default()
        }
    }

    /// À la création de la fenêtre, encore cachée : le rectangle de l'autre (deux fois : posée
    /// sur un écran d'une autre finesse, winit change d'abord sa taille).
    pub(super) fn hidden(w: &Window, place: &Place) {
        let Some(hwnd) = hwnd_of(w) else {
            return;
        };
        // (v507) En plein écran, son rectangle était l'écran : la fenêtre garde sa taille, au
        // centre de cet écran (rouverte agrandie, puis en plein écran quand elle a la main).
        let place = if place.full {
            let mut own = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut own) };
            Place {
                rect: super::centered(place.rect, (own.right - own.left, own.bottom - own.top)),
                ..*place
            }
        } else {
            *place
        };
        let wp = placement(&place, SW_HIDE.0 as u32, WINDOWPLACEMENT_FLAGS(0));
        for _ in 0..2 {
            let _ = unsafe { SetWindowPlacement(hwnd, &wp) };
        }
    }

    /// Les animations de la fenêtre (agrandir, réduire), coupées ou rendues.
    pub(super) fn transitions(w: &Window, on: bool) {
        let Some(hwnd) = hwnd_of(w) else {
            return;
        };
        let off = BOOL::from(!on);
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &off as *const BOOL as *const core::ffi::c_void,
                std::mem::size_of::<BOOL>() as u32,
            )
        };
    }

    /// La fenêtre apparaît là où était l'autre, sans prendre la main : visible, glissée sous la
    /// fenêtre qui était au-dessus de l'autre (donc derrière les mêmes ; aucune : en haut, mais
    /// sous celle qui a pris la main depuis), agrandie si l'autre l'était ; réduite si l'autre
    /// l'était, ou si la fenêtre du dessus n'est plus là. winit est mis d'accord ensuite
    /// (`set_visible` : sans effet sur une fenêtre visible). Rend vrai si les animations de la
    /// fenêtre sont coupées (à rendre quand elle prend la main).
    pub(super) fn show(w: &Window, place: &Place) -> bool {
        let Some(hwnd) = hwnd_of(w) else {
            super::show_minimized_without_focus(w);
            return false;
        };
        let under = if !place.visible {
            None
        } else if place.above != 0 {
            let a = HWND(place.above as *mut core::ffi::c_void);
            (a != hwnd && seen(a)).then_some(a)
        } else {
            let fg = unsafe { GetForegroundWindow() };
            Some(if !fg.0.is_null() && fg != hwnd && seen(fg) {
                fg
            } else {
                HWND_TOP
            })
        };
        let Some(under) = under else {
            log::info!(
                "fenêtre : relancé sans la main, ouverte réduite ({})",
                if place.visible {
                    "la fenêtre qui était devant n'est plus là"
                } else {
                    "elle l'était"
                }
            );
            // Réduite sans prendre la main, à sa place (rouverte agrandie si elle l'était) ;
            // puis winit le sait (comme `show_minimized_without_focus`).
            let flags = if place.max || place.full {
                WPF_RESTORETOMAXIMIZED
            } else {
                WINDOWPLACEMENT_FLAGS(0)
            };
            let wp = placement(&own_rect(hwnd, place), SW_SHOWMINNOACTIVE.0 as u32, flags);
            let iconic =
                unsafe { SetWindowPlacement(hwnd, &wp).is_ok() && IsIconic(hwnd).as_bool() };
            if iconic {
                unsafe {
                    SendMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
                }
                w.set_visible(true);
            } else {
                super::show_minimized_without_focus(w);
            }
            return false;
        };
        log::info!(
            "fenêtre : relancé sans la main, remise à sa place, derrière les mêmes fenêtres{}",
            if place.full {
                " (agrandie ; en plein écran quand elle aura la main)"
            } else if place.max {
                " (agrandie)"
            } else {
                ""
            }
        );
        if place.max || place.full {
            // Agrandie sans prendre la main (Windows n'a pas de commande pour ça) : réduite
            // d'abord, sans la main, puis rouverte agrandie par « afficher sans activer », qui
            // ne change pas non plus sa place parmi les fenêtres ; animations coupées.
            transitions(w, false);
            let wp = placement(
                &own_rect(hwnd, place),
                SW_SHOWMINNOACTIVE.0 as u32,
                WPF_RESTORETOMAXIMIZED,
            );
            unsafe {
                let _ = SetWindowPlacement(hwnd, &wp);
                let _ = SetWindowPos(
                    hwnd,
                    under,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            w.set_visible(true);
            return true;
        }
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                under,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        w.set_visible(true);
        false
    }
}

/// Place la fenêtre au centre de l'écran où elle s'ouvre (l'écran principal sinon).
fn center(w: &Window) {
    let Some(m) = w.current_monitor().or_else(|| w.primary_monitor()) else {
        return;
    };
    let (mp, ms) = (m.position(), m.size());
    let ws = w.outer_size();
    let x = mp.x + (ms.width as i32 - ws.width as i32) / 2;
    let y = mp.y + (ms.height as i32 - ws.height as i32) / 2;
    w.set_outer_position(winit::dpi::PhysicalPosition::new(x.max(mp.x), y.max(mp.y)));
}

/// Caractère de la touche physique `k` selon la disposition du clavier (Windows), ex. « Z »
/// pour `KeyW` en AZERTY. `None` si inconnu (ailleurs : appris quand la touche est pressée).
pub fn layout_label(k: KeyCode) -> Option<String> {
    #[cfg(windows)]
    {
        use winit::platform::scancode::PhysicalKeyExtScancode;
        #[link(name = "user32")]
        extern "system" {
            fn MapVirtualKeyW(code: u32, map_type: u32) -> u32;
        }
        let scan = winit::keyboard::PhysicalKey::Code(k).to_scancode()?;
        // MAPVK_VSC_TO_VK_EX = 3, MAPVK_VK_TO_CHAR = 2
        let vk = unsafe { MapVirtualKeyW(scan, 3) };
        if vk == 0 {
            return None;
        }
        let ch = unsafe { MapVirtualKeyW(vk, 2) } & 0x7fff_ffff; // bit haut : touche morte
        let c = char::from_u32(ch).filter(|c| !c.is_control() && !c.is_whitespace())?;
        Some(c.to_uppercase().to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = k;
        None
    }
}

/// Plantages hors Rust (pilote graphique, accès mémoire invalide…) : sous Windows, le code
/// d'exception, l'adresse et la pile d'appels sont ajoutés au fichier `path` avant la
/// fermeture du jeu.
pub fn install_native_crash_handler(path: std::path::PathBuf) {
    #[cfg(windows)]
    native_crash::install(path);
    #[cfg(not(windows))]
    let _ = path;
}

#[cfg(windows)]
mod native_crash {
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use windows::Win32::System::Diagnostics::Debug::{
        SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;

    static PATH: OnceLock<PathBuf> = OnceLock::new();

    pub fn install(path: PathBuf) {
        let _ = PATH.set(path);
        unsafe {
            SetUnhandledExceptionFilter(Some(filter));
        }
    }

    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        let mut msg = String::from("\n=== PLANTAGE (exception Windows) ===\n");
        if let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            let code = rec.ExceptionCode.0 as u32;
            let name = match code {
                0xC0000005 => "accès mémoire invalide",
                0xC00000FD => "dépassement de pile",
                0xC000001D => "instruction illégale",
                0xC0000094 => "division entière par zéro",
                0xC0000409 => "arrêt forcé (fail fast / pile corrompue)",
                0xE06D7363 => "exception C++ (pilote ou bibliothèque)",
                _ => "autre",
            };
            let addr = rec.ExceptionAddress as usize;
            let base = GetModuleHandleW(None).map(|h| h.0 as usize).unwrap_or(0);
            msg += &format!(
                "code 0x{code:08X} ({name})\nadresse 0x{addr:X} (minelib.exe + 0x{:X})\n",
                addr.wrapping_sub(base)
            );
            if code == 0xC0000005 && rec.NumberParameters >= 2 {
                let op = match rec.ExceptionInformation[0] {
                    0 => "lecture",
                    1 => "écriture",
                    8 => "exécution",
                    _ => "?",
                };
                msg += &format!("{op} à l'adresse 0x{:X}\n", rec.ExceptionInformation[1]);
            }
        }
        msg += &format!("thread : {:?}\n", std::thread::current().name());
        msg += &format!("{}\n", std::backtrace::Backtrace::force_capture());
        if let Some(p) = PATH.get() {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
            {
                let _ = f.write_all(msg.as_bytes());
            }
        }
        let _ = std::io::stderr().write_all(msg.as_bytes());
        0 // EXCEPTION_CONTINUE_SEARCH : fermeture normale après le rapport
    }
}

/// (v215) Le son du jeu n'est plus baissé par Windows pendant une communication (appel,
/// tchat vocal d'un autre logiciel : « réduire le volume des autres sons de 80 % ») : cette
/// baisse se fait lentement, et le son remonte lentement ensuite. Vaut pour la session son
/// du jeu sur la sortie par défaut ; à appeler une fois la sortie ouverte. Rend l'erreur de
/// Windows le cas échéant.
pub fn audio_no_ducking() -> Result<(), String> {
    #[cfg(windows)]
    unsafe {
        use windows::core::Interface;
        use windows::Win32::Media::Audio::{
            eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
        };
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let run = || -> windows::core::Result<()> {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
            let ctl: IAudioSessionControl2 = mgr.GetAudioSessionControl(None, 0)?.cast()?;
            ctl.SetDuckingPreference(true)
        };
        run().map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    Ok(())
}

/// Thread de fond (génération, maillages) : priorité sous celle du rendu, pour que le jeu
/// reste fluide même quand tous les cœurs travaillent.
pub fn lower_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    // (v515) Le même principe sur iPhone, Mac, Android et Linux (avant : rien).
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    qos::pose(qos::UTILITAIRE);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = gentillesse(5);
}

/// (v515) Les classes de service d'Apple (iPhone, Mac) : « les perfs sur iPhone pareil que sur
/// PC, optimisé dans le même principe » (Viendax, 12 décembre, 23 h 11). Sous Windows, les fils
/// de fond ont la priorité la plus basse et celui du jeu une haute ; sur iPhone, le noyau place
/// un fil « utilitaire » d'abord sur les cœurs économes et ne lui donne un cœur rapide que
/// libre, et le fil du jeu, « interactif », passe avant tout : le monde se charge avec ce que le
/// jeu laisse, et le téléphone chauffe moins.
#[cfg(any(target_os = "ios", target_os = "macos"))]
mod qos {
    extern "C" {
        fn pthread_set_qos_class_self_np(classe: u32, relative: i32) -> i32;
    }
    /// `QOS_CLASS_USER_INTERACTIVE`.
    pub const INTERACTIF: u32 = 0x21;
    /// `QOS_CLASS_UTILITY`.
    pub const UTILITAIRE: u32 = 0x11;

    /// La classe du fil qui appelle.
    pub fn pose(classe: u32) {
        // SAFETY : fonction de libSystem, sans pointeur ; elle ne touche qu'au fil qui appelle.
        let r = unsafe { pthread_set_qos_class_self_np(classe, 0) };
        if r != 0 {
            log::debug!("classe de service {classe:#x} refusée ({r})");
        }
    }
}

/// (v515) Android et Linux : la « gentillesse » du fil qui appelle (plus haute : il passe
/// après les autres). Sous Linux, monter au-dessus des autres demande des droits : seulement vers
/// le bas ; (v527) Android le permet à ses applis (le fil du jeu, `raise_thread_priority`). Rend
/// vrai si elle est posée.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn gentillesse(n: i32) -> bool {
    extern "C" {
        fn setpriority(qui: i32, id: u32, priorite: i32) -> i32;
        fn gettid() -> i32;
    }
    // SAFETY : fonctions de la libc, sans pointeur ; sous Linux, `setpriority` sur un numéro de
    // fil ne règle que ce fil (PRIO_PROCESS vaut 0).
    unsafe {
        let fil = gettid();
        fil > 0 && setpriority(0, fil as u32, n) == 0
    }
}

/// (v515) L'état thermique de l'appareil : 0 normal, 1 tiède, 2 chaud (le système ralentit déjà
/// le processeur et la carte graphique), 3 critique. iPhone : `NSProcessInfo.thermalState` ;
/// (v527) Android 11 et plus : `AThermal_getCurrentThermalStatus` (`chaleur_android`, dans la
/// même échelle : `android_thermal_level`) ; ailleurs (et Android d'avant), toujours 0.
pub fn thermal_state() -> u8 {
    #[cfg(target_os = "ios")]
    {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        // SAFETY : `processInfo` existe toujours ; `thermalState` rend un NSInteger.
        unsafe {
            let p: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
            if p.is_null() {
                return 0;
            }
            let s: isize = msg_send![p, thermalState];
            s.clamp(0, 3) as u8
        }
    }
    #[cfg(target_os = "android")]
    {
        chaleur_android::etat()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        0
    }
}

/// (v527) L'état thermique d'Android (`AThermalStatus` : 0 aucun, 1 léger, 2 modéré, 3 sévère,
/// 4 critique, 5 urgence, 6 arrêt ; -1 : illisible) dans l'échelle de l'iPhone, d'après ce que
/// chacun en dit : léger (« ralenti sans que ça se voie ») comme tiède (« un peu plus chaud ») ;
/// modéré (« ça se voit peu ») comme chaud (« les performances baissent ») ; sévère et au-delà
/// (« ça se voit beaucoup ») comme critique (« il doit refroidir »).
pub fn android_thermal_level(statut: i32) -> u8 {
    match statut {
        i32::MIN..=0 => 0,
        1 => 1,
        2 => 2,
        _ => 3,
    }
}

/// (v527) L'état thermique d'Android, par l'API thermique du NDK (Android 11, API 30). Le jeu
/// s'ouvre dès Android 8 : les fonctions sont cherchées dans `libandroid.so` à la première
/// demande (absentes : toujours normal, comme avant), puis gardées.
#[cfg(target_os = "android")]
mod chaleur_android {
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    #[link(name = "dl")]
    extern "C" {
        fn dlopen(nom: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(bibliotheque: *mut c_void, nom: *const c_char) -> *mut c_void;
    }
    /// `RTLD_NOW`.
    const TOUT_DE_SUITE: c_int = 2;
    type Acquerir = unsafe extern "C" fn() -> *mut c_void;
    type Lire = unsafe extern "C" fn(*mut c_void) -> c_int;

    /// Le gestionnaire thermique (gardé tout le programme, jamais rendu) et la fonction qui en
    /// lit l'état.
    struct Thermique {
        gestionnaire: usize,
        lire: Lire,
    }

    static THERMIQUE: OnceLock<Option<Thermique>> = OnceLock::new();

    fn ouvrir() -> Option<Thermique> {
        // SAFETY : `dlopen` et `dlsym` reçoivent des noms terminés par un zéro ; `libandroid.so`
        // est déjà chargée (l'activité du jeu en vient), la poignée la garde chargée. Les deux
        // fonctions trouvées ont les signatures du NDK (`android/thermal.h`) : elles sont
        // converties vers ces types seulement si elles existent.
        unsafe {
            let lib = dlopen(c"libandroid.so".as_ptr(), TOUT_DE_SUITE);
            if lib.is_null() {
                return None;
            }
            let acquerir = dlsym(lib, c"AThermal_acquireManager".as_ptr());
            let lire = dlsym(lib, c"AThermal_getCurrentThermalStatus".as_ptr());
            if acquerir.is_null() || lire.is_null() {
                return None;
            }
            let acquerir = std::mem::transmute::<*mut c_void, Acquerir>(acquerir);
            let lire = std::mem::transmute::<*mut c_void, Lire>(lire);
            let gestionnaire = acquerir();
            (!gestionnaire.is_null()).then_some(Thermique {
                gestionnaire: gestionnaire as usize,
                lire,
            })
        }
    }

    /// L'état, dans l'échelle de l'iPhone (`android_thermal_level`).
    pub fn etat() -> u8 {
        let t = THERMIQUE.get_or_init(|| {
            let t = ouvrir();
            if t.is_some() {
                log::info!("état thermique : suivi par Android (API thermique du NDK)");
            } else {
                log::info!(
                    "état thermique : pas d'API thermique (Android 10 ou avant) : pas suivi"
                );
            }
            t
        });
        let Some(t) = t else {
            return 0;
        };
        // SAFETY : le gestionnaire vit tout le programme (jamais rendu) et la fonction est celle
        // du NDK qui va avec ; le jeu ne demande l'état que de son fil (toutes les 2 s).
        let statut = unsafe { (t.lire)(t.gestionnaire as *mut c_void) };
        super::android_thermal_level(statut)
    }
}

/// Thread de fond en répartition uniforme : priorité la plus basse, il ne prend que le temps
/// que le jeu et le rendu laissent libre sur chaque cœur.
pub fn lowest_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    // (v515) Voir `qos` et `gentillesse`.
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    qos::pose(qos::UTILITAIRE);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = gentillesse(10);
}

/// Thread du jeu et du rendu : passe avant les tâches de fond sur n'importe quel cœur.
pub fn raise_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    // (v515) Voir `qos`.
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    qos::pose(qos::INTERACTIF);
    // (v527) « Ça doit être pareil sur Android, les optis » (Viendax, 13 décembre) : comme le
    // fil « interactif » de l'iPhone, celui du jeu passe avant les autres fils de l'appli et des
    // applis de fond. -4, la priorité des fils d'affichage d'Android (`THREAD_PRIORITY_DISPLAY`) :
    // une appli peut monter ses propres fils (Android règle RLIMIT_NICE de 19 à -20 pour toutes) ;
    // sous la voix (-16 et plus) et l'affichage du système. Refusée, rien ne change.
    #[cfg(target_os = "android")]
    {
        if gentillesse(ANDROID_GAME_NICE) {
            log::info!(
                "fil du jeu : priorité {ANDROID_GAME_NICE} (celle de l'affichage d'Android)"
            );
        } else {
            log::info!(
                "fil du jeu : priorité {ANDROID_GAME_NICE} refusée par Android (il reste à 0)"
            );
        }
    }
}

/// (v527) La « gentillesse » du fil du jeu sur Android : -4 (`THREAD_PRIORITY_DISPLAY`).
#[cfg(target_os = "android")]
const ANDROID_GAME_NICE: i32 = -4;

/// Carte graphique vue par Windows (DXGI).
#[derive(Clone, Debug)]
pub struct GpuAdapter {
    pub name: String,
    /// Mémoire vidéo dédiée (octets) : 0 ou presque pour une partie graphique intégrée.
    pub dedicated: u64,
    /// Mémoire système partagée utilisable (octets).
    pub shared: u64,
    /// Un écran est branché sur cette carte (sinon ses images sont recopiées vers une autre).
    pub has_display: bool,
}

/// Cartes graphiques de la machine et écrans branchés dessus (Windows ; vide ailleurs).
pub fn gpu_adapters() -> Vec<GpuAdapter> {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
        };
        let mut out = Vec::new();
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        for i in 0.. {
            let Ok(a) = factory.EnumAdapters1(i) else {
                break;
            };
            let Ok(desc) = a.GetDesc1() else { continue };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            out.push(GpuAdapter {
                name: String::from_utf16_lossy(&desc.Description[..len])
                    .trim()
                    .to_string(),
                dedicated: desc.DedicatedVideoMemory as u64,
                shared: desc.SharedSystemMemory as u64,
                has_display: a.EnumOutputs(0).is_ok(),
            });
        }
        out
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Écrans branchés directement sur la carte nommée `name` (noms Windows, « \\.\DISPLAY2 »).
/// Sur un portable Optimus sans MUX, l'écran intégré est sur la puce Intel ; une prise
/// (souvent la HDMI) peut être reliée à la carte dédiée : un écran branché là n'a pas de
/// recopie entre les cartes.
pub fn gpu_output_names(name: &str) -> Vec<String> {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
        let mut out = Vec::new();
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        for i in 0.. {
            let Ok(a) = factory.EnumAdapters1(i) else {
                break;
            };
            let Ok(desc) = a.GetDesc1() else { continue };
            let len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let n = String::from_utf16_lossy(&desc.Description[..len])
                .trim()
                .to_string();
            if n.is_empty() || !(name.contains(&n) || n.contains(name)) {
                continue;
            }
            for j in 0.. {
                let Ok(o) = a.EnumOutputs(j) else { break };
                if let Ok(d) = o.GetDesc() {
                    let len = d
                        .DeviceName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(d.DeviceName.len());
                    out.push(String::from_utf16_lossy(&d.DeviceName[..len]));
                }
            }
        }
        out
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        Vec::new()
    }
}

/// Mémoire vidéo réellement utilisée par le jeu sur une carte, et budget que Windows lui
/// accorde (DXGI). Au-delà du budget, Windows déplace des données vers la mémoire vive :
/// la carte se bloque alors pendant des dizaines de millisecondes.
pub struct VramMonitor {
    #[cfg(windows)]
    adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter3,
}

impl VramMonitor {
    /// Carte dont le nom ressemble à `name` (celle qui dessine).
    pub fn new(name: &str) -> Option<Self> {
        #[cfg(windows)]
        unsafe {
            use windows::core::Interface;
            use windows::Win32::Graphics::Dxgi::{
                CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1,
            };
            let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
            for i in 0.. {
                let a = factory.EnumAdapters1(i).ok()?;
                let Ok(desc) = a.GetDesc1() else { continue };
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let n = String::from_utf16_lossy(&desc.Description[..len])
                    .trim()
                    .to_string();
                if !n.is_empty() && (name.contains(&n) || n.contains(name)) {
                    return a
                        .cast::<IDXGIAdapter3>()
                        .ok()
                        .map(|adapter| Self { adapter });
                }
            }
            None
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            None
        }
    }

    /// (utilisée, budget) en octets.
    pub fn query(&self) -> Option<(u64, u64)> {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Graphics::Dxgi::{
                DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
            };
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            self.adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                .ok()?;
            Some((info.CurrentUsage, info.Budget))
        }
        #[cfg(not(windows))]
        None
    }
}

/// Mémoire vive (octets) : (totale, disponible).
pub fn memory_info() -> (u64, u64) {
    let mut sys = sysinfo::System::new_with_specifics(
        sysinfo::RefreshKind::nothing().with_memory(sysinfo::MemoryRefreshKind::everything()),
    );
    sys.refresh_memory();
    (sys.total_memory(), sys.available_memory())
}

/// Touches tenues que le système dit relâchées : le message de relâchement a été perdu ou
/// arrive en retard (file des messages encombrée) ; sans ce contrôle, le joueur continuait
/// d'avancer après avoir lâché la touche. Chaque image, l'état réel du clavier fait foi.
#[cfg(windows)]
fn release_stale_keys(input: &mut Input) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, MAPVK_VSC_TO_VK_EX,
    };
    use winit::platform::scancode::PhysicalKeyExtScancode;
    let down = |code: KeyCode| {
        let Some(sc) = PhysicalKey::Code(code).to_scancode() else {
            return false;
        };
        // SAFETY : simples lectures de l'état du clavier.
        let vk = unsafe { MapVirtualKeyW(sc, MAPVK_VSC_TO_VK_EX) };
        vk != 0 && unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0
    };
    // Touche relâchée d'après le clavier il y a plus d'un dixième de seconde, et que
    // Windows voit toujours enfoncée : un logiciel a avalé son relâchement. Le jeu l'a
    // déjà relâchée ; on le note une fois (c'est la cause du « ça continue d'avancer »).
    let mut waiting = std::mem::take(&mut input.raw_released);
    waiting.retain(|&(code, at)| {
        if at.elapsed().as_secs_f32() < 0.1 {
            return true;
        }
        if down(code) && !input.raw_down.contains(&code) && input.raw_warned.insert(code) {
            log::warn!(
                "touche {code:?} : le clavier l'a relâchée mais Windows la voit encore \
                 enfoncée (un logiciel intercepte le clavier : macro, superposition, \
                 pilote) ; le jeu suit le clavier"
            );
        }
        false
    });
    input.raw_released = waiting;
    let stale: Vec<KeyCode> = input
        .held
        .iter()
        .copied()
        .filter(|&code| {
            let Some(sc) = PhysicalKey::Code(code).to_scancode() else {
                return false;
            };
            // SAFETY : simples lectures de l'état du clavier.
            let vk = unsafe { MapVirtualKeyW(sc, MAPVK_VSC_TO_VK_EX) };
            vk != 0 && unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 == 0
        })
        .collect();
    for code in stale {
        let since = input
            .pressed_at
            .get(&code)
            .map_or(0.0, |t| t.elapsed().as_secs_f32());
        log::info!(
            "touche {code:?} relâchée sans message du système : rattrapée ({since:.2} s après l'appui)"
        );
        input.release_now(code);
        input.note_release(code, "état du système");
    }
}

/// Touches filtrées de Windows (accessibilité) : quand elles sont actives, Windows attend
/// avant d'accepter un appui, ou ignore les appuis rapprochés. `None` : inactives.
/// (Elles s'activent aussi en tenant Maj droite 8 s, ce qui arrive en courant.)
#[cfg(windows)]
pub fn filter_keys() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETFILTERKEYS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    #[repr(C)]
    #[derive(Default)]
    struct FilterKeys {
        size: u32,
        flags: u32,
        wait_ms: u32,
        delay_ms: u32,
        repeat_ms: u32,
        bounce_ms: u32,
    }
    let mut fk = FilterKeys {
        size: std::mem::size_of::<FilterKeys>() as u32,
        ..FilterKeys::default()
    };
    // SAFETY : lecture d'un réglage dans une structure de la taille annoncée.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETFILTERKEYS,
            fk.size,
            Some(&mut fk as *mut FilterKeys as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    (ok.is_ok() && fk.flags & 1 != 0).then(|| {
        format!(
            "touches filtrées de Windows ACTIVES : appui accepté après {} ms, appuis \
             rapprochés ignorés pendant {} ms (Paramètres > Accessibilité > Clavier)",
            fk.wait_ms, fk.bounce_ms
        )
    })
}

#[cfg(not(windows))]
pub fn filter_keys() -> Option<String> {
    None
}

/// La touche `code` est-elle enfoncée en ce moment d'après l'état du système (mis à jour
/// avant que le message de Windows n'arrive dans la file du jeu) ?
#[cfg(windows)]
fn key_down_now(code: KeyCode) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, MAPVK_VSC_TO_VK_EX,
    };
    use winit::platform::scancode::PhysicalKeyExtScancode;
    let Some(sc) = PhysicalKey::Code(code).to_scancode() else {
        return false;
    };
    // SAFETY : simples lectures de l'état du clavier.
    let vk = unsafe { MapVirtualKeyW(sc, MAPVK_VSC_TO_VK_EX) };
    vk != 0 && unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0
}

#[cfg(not(windows))]
fn key_down_now(_code: KeyCode) -> bool {
    false
}

/// Touches de jeu regardées à chaque image (lettres, chiffres, espace, modificateurs,
/// flèches) : un appui sans message de Windows est quand même vu.
const WATCHED: &[KeyCode] = &[
    KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyC, KeyCode::KeyD, KeyCode::KeyE,
    KeyCode::KeyF, KeyCode::KeyG, KeyCode::KeyH, KeyCode::KeyI, KeyCode::KeyJ,
    KeyCode::KeyK, KeyCode::KeyL, KeyCode::KeyM, KeyCode::KeyN, KeyCode::KeyO,
    KeyCode::KeyP, KeyCode::KeyQ, KeyCode::KeyR, KeyCode::KeyS, KeyCode::KeyT,
    KeyCode::KeyU, KeyCode::KeyV, KeyCode::KeyW, KeyCode::KeyX, KeyCode::KeyY,
    KeyCode::KeyZ, KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3,
    KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8,
    KeyCode::Digit9, KeyCode::Space, KeyCode::ShiftLeft, KeyCode::ShiftRight,
    KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::AltLeft, KeyCode::Tab,
    KeyCode::ArrowUp, KeyCode::ArrowDown, KeyCode::ArrowLeft, KeyCode::ArrowRight,
];

/// Appui qu'aucun message n'a annoncé : la touche est enfoncée d'après l'état du système,
/// pas encore pour le jeu. Avec la saisie brute, seulement si le clavier lui-même la dit
/// enfoncée aussi (l'état du système peut garder enfoncée une touche dont un logiciel a
/// avalé le relâchement) ; sans elle, parmi les touches de jeu courantes. Jamais une touche
/// relâchée faute de répétitions (`soft`), pour la même raison.
fn catch_missed_presses(input: &mut Input) {
    if !input.focused {
        return;
    }
    let candidates: Vec<KeyCode> = if input.raw_seen {
        input.raw_down.iter().copied().collect()
    } else {
        WATCHED.to_vec()
    };
    let missed: Vec<KeyCode> = candidates
        .into_iter()
        .filter(|k| !input.held.contains(k) && !input.soft.contains(k) && key_down_now(*k))
        .collect();
    for code in missed {
        input.press_now(code, "état du système");
    }
}

#[cfg(not(windows))]
fn release_stale_keys(_input: &mut Input) {}

/// Secondes écoulées depuis le lancement (pour dater les touches au millième).
fn uptime() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Nom de l'appareil d'un événement brut (`None` : aucun, la frappe vient d'un logiciel).
#[cfg(windows)]
fn device_name(id: &DeviceId) -> Option<String> {
    use winit::platform::windows::DeviceIdExtWindows;
    id.persistent_identifier()
}

#[cfg(not(windows))]
fn device_name(_id: &DeviceId) -> Option<String> {
    Some("clavier".into())
}

/// Temps écoulé (ms) depuis la date que Windows a donnée au message en cours de
/// traitement.
#[cfg(windows)]
fn message_lag_ms() -> u32 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::WindowsAndMessaging::GetMessageTime;
    // SAFETY : simples lectures (heure du système, date du dernier message de ce fil).
    let (now, at) = unsafe { (GetTickCount(), GetMessageTime() as u32) };
    let lag = now.wrapping_sub(at);
    // (Horloges à 16 ms près ; une date « dans le futur » compte pour zéro.)
    if lag > u32::MAX / 2 {
        0
    } else {
        lag
    }
}

#[cfg(not(windows))]
fn message_lag_ms() -> u32 {
    0
}

/// Répétition automatique du clavier : la version 116 la réduisait pendant le jeu (sans
/// effet prouvé). Il ne reste que la remise du réglage du joueur si cette version s'était
/// arrêtée brutalement.
mod key_repeat {
    #[cfg(windows)]
    pub fn restore_leftover() {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_SETKEYBOARDDELAY, SPI_SETKEYBOARDSPEED,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let file = std::env::temp_dir().join("minelib_repetition_clavier.txt");
        let Ok(text) = std::fs::read_to_string(&file) else {
            return;
        };
        let mut n = text
            .split_whitespace()
            .filter_map(|v| v.parse::<u32>().ok());
        if let (Some(speed), Some(delay)) = (n.next(), n.next()) {
            let none = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
            // SAFETY : deux réglages passés par valeur, sans écriture dans le profil.
            unsafe {
                let _ = SystemParametersInfoW(SPI_SETKEYBOARDSPEED, speed.min(31), None, none);
                let _ = SystemParametersInfoW(SPI_SETKEYBOARDDELAY, delay.min(3), None, none);
            }
            log::info!("clavier : répétition automatique du joueur remise");
        }
        let _ = std::fs::remove_file(file);
    }

    #[cfg(not(windows))]
    pub fn restore_leftover() {}
}

#[cfg(test)]
mod tests {

    /// (v527) « Ça doit être pareil sur Android, les optis » (Viendax, 13 décembre) : l'état
    /// thermique d'Android dans l'échelle de l'iPhone, pour que le jeu y réagisse pareil
    /// (`heat_policy` : chaud, l'image du monde plus petite ; critique, 30 images par seconde).
    /// Sur PC, toujours normal.
    #[test]
    fn android_heat_uses_the_iphone_scale() {
        let niveaux: Vec<u8> = (-1..=6).map(super::android_thermal_level).collect();
        assert_eq!(niveaux, [0, 0, 1, 2, 3, 3, 3, 3]);
        assert_eq!(super::android_thermal_level(i32::MIN), 0);
        assert_eq!(super::android_thermal_level(i32::MAX), 3);
        assert_eq!(super::thermal_state(), 0);
        // Le fil du jeu monte sur Android comme sur iPhone (pas sous Linux : il faudrait des
        // droits), sous la voix et l'affichage du système.
        let src = include_str!("lib.rs");
        let haut = src
            .split("pub fn raise_thread_priority()")
            .nth(1)
            .unwrap_or("");
        let haut = &haut[..haut.find("\n}\n").unwrap_or(0)];
        assert!(haut.contains("qos::pose(qos::INTERACTIF)"), "iPhone");
        assert!(haut.contains("gentillesse(ANDROID_GAME_NICE)"), "Android");
        assert!(src.contains("const ANDROID_GAME_NICE: i32 = -4;"));
    }

    /// (v524) « J'ai eu un écran noir au milieu » (Viendax, 13 décembre, sur l'iPhone) :
    /// l'écran de lancement partait à la troisième image de la boucle, même si le jeu n'avait
    /// encore rien mis à l'écran. Il reste jusqu'à deux images du jeu finies par la carte, ou
    /// `SPLASH_MAX_S` secondes si le jeu ne dessine rien.
    /// (v526) La barre de l'écran de lancement avance dès le départ, toujours, sans revenir en
    /// arrière, puis s'arrête à la dernière image clé (la barre du jeu en repart).
    #[test]
    fn the_launch_screen_bar_moves_from_the_start() {
        assert_eq!(super::splash_bar_at(0.0), 0.0);
        assert!((super::splash_bar_at(0.25) - 0.03).abs() < 1e-6);
        let mut avant = 0.0;
        for i in 1..=300 {
            let v = super::splash_bar_at(i as f32 * 0.05);
            assert!(v >= avant, "{i}");
            avant = v;
        }
        let fin = super::SPLASH_BAR[super::SPLASH_BAR.len() - 1].1;
        assert_eq!(super::splash_bar_at(12.0), fin);
        assert_eq!(super::splash_bar_at(60.0), fin);
        assert!(fin < 0.33, "sous le tiers où la barre du jeu commence");
        // Rien sur PC (pas d'écran de lancement).
        assert!(super::splash_progress().is_none());
    }

    #[test]
    fn the_launch_screen_waits_for_the_game_on_screen() {
        assert!(!super::splash_can_go(0, 0.5));
        assert!(!super::splash_can_go(1, 3.0));
        assert!(super::splash_can_go(2, 0.1));
        assert!(super::splash_can_go(0, super::SPLASH_MAX_S));
        super::set_frames_finished(5);
        assert_eq!(super::frames_finished(), 5);
        super::set_frames_finished(0);
    }

    /// (v498) Le jeu relancé par un jeu sans la main le sait une fois (`BACKGROUND_ENV`, lue
    /// puis retirée : ses propres relances ne la transmettent que si elles partent, elles
    /// aussi, d'un jeu sans la main) ; sans fenêtre, il n'a pas la main. (v503) Sous Windows, la
    /// variable dit aussi où était la fenêtre ; « 1 » (un jeu d'avant) : réduite, sans plus.
    #[test]
    fn a_relaunch_from_the_background_is_known_once() {
        std::env::set_var(super::BACKGROUND_ENV, "1");
        assert_eq!(super::take_start(), super::Start::Minimized);
        assert!(std::env::var_os(super::BACKGROUND_ENV).is_none());
        assert_eq!(super::take_start(), super::Start::Focused);
        assert!(!super::window_focused());
        // Sans la main et sans fenêtre connue : « 1 ».
        assert_eq!(super::relaunch_background().as_deref(), Some("1"));
    }

    /// (v503) « Le jeu s'est ouvert minimisé alors qu'il était pas minimisé ni derrière une
    /// autre fenêtre » : le jeu qui se relance sans la main dit où était sa fenêtre (visible ou
    /// réduite, son rectangle, agrandie ou non, la fenêtre juste au-dessus) ; le nouveau la
    /// remet là, sans prendre la main (jamais une commande de Windows qui active la fenêtre).
    #[test]
    fn a_window_relaunched_without_focus_comes_back_where_it_was() {
        let place = super::Place {
            visible: true,
            rect: (-1500, 40, -200, 800),
            max: false,
            full: false,
            above: 0x3a_09c4,
        };
        let v = super::background_value(&place);
        assert_eq!(v, "visible;-1500,40,-200,800;0;3803588");
        assert_eq!(super::parse_background(&v), Some(place));
        let reduite = super::Place {
            visible: false,
            max: true,
            above: 0,
            ..place
        };
        assert_eq!(
            super::parse_background(&super::background_value(&reduite)),
            Some(reduite)
        );
        for faux in [
            "1",
            "",
            "visible",
            "visible;1,2,3;0;0",
            "visible;10,10,5,20;0;0",
            "visible;0,0,10,10;3;0",
            "devant;0,0,10,10;0;0",
            "visible;0,0,10,10;0;0;encore",
        ] {
            assert_eq!(super::parse_background(faux), None, "{faux}");
        }
        std::env::set_var(super::BACKGROUND_ENV, &v);
        assert_eq!(super::take_start(), super::Start::Placed(place));
        assert!(std::env::var_os(super::BACKGROUND_ENV).is_none());
        // (v507) En plein écran : « 2 » ; rouverte agrandie, de sa taille au centre de l'écran.
        let plein = super::Place {
            rect: (-1920, 0, 0, 1080),
            full: true,
            ..place
        };
        let v = super::background_value(&plein);
        assert_eq!(v, "visible;-1920,0,0,1080;2;3803588");
        assert_eq!(super::parse_background(&v), Some(plein));
        assert_eq!(
            super::centered((-1920, 0, 0, 1080), (1280, 720)),
            (-1600, 180, -320, 900)
        );
        assert_eq!(
            super::centered((0, 0, 800, 600), (1280, 720)),
            (0, 0, 800, 600)
        );
        // Sous Windows : jamais une commande qui active la fenêtre ; la fenêtre du dessus vérifiée.
        let src = include_str!("lib.rs");
        let m = &src[src.find("mod win_place {").unwrap()..];
        let m = &m[..m.find("\n}\n").unwrap()];
        for active in [
            "SW_SHOWNORMAL",
            "SW_SHOWMAXIMIZED",
            "SW_RESTORE",
            "SW_SHOW,",
            "SetForegroundWindow",
        ] {
            assert!(!m.contains(active), "{active}");
        }
        let show = &m[m.find("pub(super) fn show(").unwrap()..];
        assert!(show.contains("(a != hwnd && seen(a)).then_some(a)"));
        assert_eq!(show.matches("SetWindowPos(").count(), 2);
        assert_eq!(show.matches("SWP_NOACTIVATE").count(), 2);
        assert!(show.contains("WPF_RESTORETOMAXIMIZED"));
        // La place est prise par la fenêtre encore cachée, puis montrée sans être recentrée.
        let created = &src[src.find("win_place::remember(&window);").unwrap()..];
        assert!(
            created.find("win_place::hidden(&window, &place);").unwrap()
                < created.find("self.game.on_ready(window.clone());").unwrap()
        );
        assert!(src.contains("&& !matches!(self.start, Start::Placed(_))"));
        // (v507) « Bah règle » : pas de plein écran avant que la fenêtre relancée sans la main
        // l'ait (winit active la fenêtre en y passant) ; en plein écran, rouverte agrandie.
        let start = &src[src.find("    let start = take_start();").unwrap()..];
        let start = &start[..start.find("let mut app = App {").unwrap()];
        assert!(
            start.contains("FOCUS_PENDING.store(") && start.contains("start != Start::Focused,")
        );
        let focused = &src[src.find("WindowEvent::Focused(true) => {").unwrap()..];
        let focused = &focused[..focused.find("WindowEvent::Focused(false)").unwrap()];
        assert!(focused.contains("FOCUS_PENDING.store(false"));
        assert!(show.contains("if place.max || place.full {"));
        assert!(m.contains("GetWindowLongW(hwnd, GWL_STYLE) } as u32 & WS_CAPTION.0 == 0"));
        let game = include_str!("../../app/src/main.rs");
        let full = &game[game
            .find("if self.applied_fullscreen != Some(self.options.fullscreen)")
            .unwrap()..];
        let full = &full[..full.find("window.set_fullscreen(").unwrap()];
        assert!(full.contains("&& !minelib_platform::focus_pending()"));
    }

    /// (v501) « Elle démarre puis elle se minimise : tu peux pas la démarrer directement
    /// minimisée ? » : un jeu relancé en arrière-plan n'est jamais montré en grand avant d'être
    /// réduit (la fenêtre cachée apparaît réduite, puis winit le sait : réduite, puis visible) ;
    /// et elle n'est plus créée « inactive » (winit remettrait en grand une fenêtre réduite).
    #[test]
    fn a_relaunched_window_appears_minimized_at_once() {
        let src = include_str!("lib.rs");
        let show = &src[src.find("                Start::Minimized => {\n").unwrap()..];
        let background = &show[..show.find("                }\n").unwrap()];
        assert!(background.contains("show_minimized_without_focus(&w);"));
        assert!(!background.contains("set_visible"));
        assert!(!src.contains(concat!(".with_", "active(")));
        let f = &src[src
            .find("fn show_minimized_without_focus(w: &Window) {")
            .unwrap()..];
        let f = &f[..f.find("\n}\n").unwrap()];
        let hidden_shown_minimized = f.find("ShowWindow(hwnd, SW_SHOWMINNOACTIVE)").unwrap();
        let winit_knows_minimized = f.find("SendMessageW(hwnd, WM_SYSCOMMAND").unwrap();
        let winit_knows_visible = f.find("w.set_visible(true);").unwrap();
        assert!(hidden_shown_minimized < winit_knows_minimized);
        assert!(winit_knows_minimized < winit_knows_visible);
    }

    /// (v250) Ctrl+V colle sans écrire « v » ; Alt Gr tape toujours « @ ».
    #[test]
    fn ctrl_plus_une_lettre_n_ecrit_rien_mais_alt_gr_si() {
        let h = |ks: &[KeyCode]| ks.iter().copied().collect::<HashSet<KeyCode>>();
        assert!(raccourci(&h(&[KeyCode::ControlLeft])));
        assert!(raccourci(&h(&[KeyCode::ControlRight, KeyCode::ShiftLeft])));
        assert!(!raccourci(&h(&[KeyCode::ControlLeft, KeyCode::AltRight])));
        assert!(!raccourci(&h(&[KeyCode::ControlLeft, KeyCode::AltLeft])));
        assert!(!raccourci(&h(&[KeyCode::ShiftLeft])));
        assert!(!raccourci(&h(&[])));
    }
    use super::*;

    /// (v482) Le clavier à l'écran de l'iPhone : les lettres vont au champ, « Retour » est
    /// une Entrée vue pendant une image, puis relâchée.
    #[test]
    fn le_clavier_de_l_iphone_ecrit_et_retour_vaut_entree() {
        let mut i = Input {
            focused: true,
            ..Input::default()
        };
        i.soft_text("é");
        i.soft_text("t");
        i.soft_text("\n");
        assert_eq!(i.text, "ét");
        assert!(i.pressed(KeyCode::Enter) && i.held(KeyCode::Enter));
        i.end_frame();
        assert!(i.text.is_empty());
        assert!(!i.held(KeyCode::Enter) && !i.pressed(KeyCode::Enter));
        // Un caractère de contrôle n'écrit rien.
        i.soft_text("\u{7}");
        assert!(i.text.is_empty());
    }

    /// (v484) Le clavier à l'écran se ferme d'une tape hors des champs ou par « Retour », même
    /// quand un champ garde la main (formulaires du compte), et se rouvre d'une tape sur un champ.
    #[test]
    fn le_joueur_ferme_le_clavier_meme_si_le_champ_garde_la_main() {
        // (v526) La tape qui ferme le clavier est le doigt relevé : le bouton touché reçoit son
        // appui à sa place (l'interface ne redescend qu'après), et le relâcher ne tombe plus sur
        // le champ de texte qui était au-dessus.
        let src = include_str!("lib.rs");
        assert!(src.contains(
            "self.keyboard_shown,\n                self.input.mouse_released(Mouse::Left),"
        ));
        // (fermé, champ qui a la main, champ touché, clavier ouvert, tape, Entrée)
        // Formulaire du compte : le champ a la main, le clavier est ouvert.
        assert!(!keyboard_closed_after(
            false, true, false, true, false, false
        ));
        // Tape ailleurs (bouton, fond) : fermé, et le reste tant que personne ne touche un champ.
        assert!(keyboard_closed_after(false, true, false, true, true, false));
        assert!(keyboard_closed_after(
            true, true, false, false, false, false
        ));
        // « Retour » : fermé aussi.
        assert!(keyboard_closed_after(false, true, false, true, false, true));
        // Tape sur un champ : rouvert.
        assert!(!keyboard_closed_after(true, true, true, false, true, false));
        // Plus aucun champ n'a la main (autre page) : oublié, le prochain champ ouvre le clavier.
        assert!(!keyboard_closed_after(
            true, false, false, false, false, false
        ));
        // Clavier pas encore ouvert : la tape qui mène au formulaire ne le ferme pas d'avance.
        assert!(!keyboard_closed_after(
            false, true, false, false, true, false
        ));

        // Le champ des menus ne demande le clavier que s'il n'a pas été fermé.
        use std::sync::atomic::Ordering::Relaxed;
        TEXT_WANTED.store(false, Relaxed);
        KEYBOARD_CLOSED.store(true, Relaxed);
        text_field(true, false);
        assert!(!TEXT_WANTED.swap(false, Relaxed));
        KEYBOARD_CLOSED.store(false, Relaxed);
        text_field(true, false);
        assert!(TEXT_WANTED.swap(false, Relaxed));
        assert!(FIELD_FOCUSED.swap(false, Relaxed));
        assert!(!FIELD_TAPPED.swap(false, Relaxed));
    }

    #[test]
    fn un_appui_plus_bref_qu_une_image_est_vu_une_image() {
        let mut i = Input {
            focused: true,
            ..Input::default()
        };
        i.press_now(KeyCode::KeyW, "message de Windows");
        assert!(i.release_now(KeyCode::KeyW));
        // Relâchée dans la même image : encore tenue pour cette image.
        assert!(i.held(KeyCode::KeyW) && i.pressed(KeyCode::KeyW));
        i.end_frame();
        assert!(!i.held(KeyCode::KeyW));
        assert_eq!(i.press_stats.taps, 1);
        // Tenue sur deux images : relâchée tout de suite.
        i.press_now(KeyCode::KeyW, "message de Windows");
        i.end_frame();
        assert!(i.release_now(KeyCode::KeyW));
        assert!(!i.held(KeyCode::KeyW));
        assert!(!i.release_now(KeyCode::KeyW));
    }

    #[test]
    fn appui_vu_par_le_clavier_puis_confirme_par_windows() {
        let mut i = Input {
            focused: true,
            ..Input::default()
        };
        i.press_now(KeyCode::KeyW, "clavier (saisie brute)");
        assert!(i.held(KeyCode::KeyW) && i.pressed(KeyCode::KeyW));
        std::thread::sleep(std::time::Duration::from_millis(5));
        i.confirm_press(KeyCode::KeyW);
        assert_eq!((i.press_stats.by_raw, i.press_stats.late), (1, 1));
        assert!(i.press_stats.late_max >= 4.0);
        // Un appui jamais confirmé par Windows (relâché avant) est compté.
        i.end_frame();
        i.press_now(KeyCode::KeyA, "clavier (saisie brute)");
        i.end_frame();
        assert!(i.release_now(KeyCode::KeyA));
        assert_eq!(i.press_stats.missing, 1);
        assert_eq!(i.press_stats.total, 2);
    }

    #[test]
    fn un_appui_annonce_par_le_clavier_ne_l_est_pas_deux_fois() {
        let mut i = Input {
            focused: true,
            ..Input::default()
        };
        // Vu par le clavier à l'image 1, message de Windows à l'image 2.
        i.press_now(KeyCode::KeyE, "clavier (saisie brute)");
        assert!(i.pressed(KeyCode::KeyE));
        i.end_frame();
        assert!(i.early_press.contains_key(&KeyCode::KeyE));
        assert!(i.held(KeyCode::KeyE) && !i.pressed(KeyCode::KeyE));
    }

    /// (v477) Le joystick de gauche : pousser vers le haut fait avancer (W), vers le bas et la
    /// droite fait reculer en allant à droite (S + D) ; lever le doigt arrête tout.
    /// (v490) « Quand je touche l'écran de tout en bas, vraiment tout en bas, vers le milieu
    /// […] tu ne fais pas bouger la tête du joueur » : un doigt posé dans la zone du trait
    /// d'accueil ne commande rien, même s'il glisse ensuite hors de la zone, jusqu'à ce qu'il se
    /// lève ; un doigt posé ailleurs commande, même s'il passe par la zone.
    #[test]
    fn un_doigt_pose_sur_le_trait_d_accueil_ne_commande_rien() {
        // iPhone 13 en paysage : 2 532 × 1 170 pixels, bord sûr du bas 63 pixels.
        let z = home_indicator_zone(2532.0, 63.0);
        let (milieu, large) = ((z[0] + z[1]) / 2.0, z[1] - z[0]);
        assert!((milieu - 1266.0).abs() < 1.0 && (1050.0..1100.0).contains(&large), "{z:?}");
        set_gesture_zone(z[0], z[1], z[2]);
        let ecran = (2532.0, 1170.0);
        assert!(in_gesture_zone((1266.0, 1160.0), ecran) && in_gesture_zone((800.0, 1110.0), ecran));
        assert!(!in_gesture_zone((1266.0, 1100.0), ecran), "au-dessus de la bande");
        assert!(!in_gesture_zone((300.0, 1160.0), ecran) && !in_gesture_zone((2300.0, 1160.0), ecran), "les coins restent au jeu");
        let mut t = TouchControls::default();
        assert!(t.system_gesture(TouchPhase::Started, 7, true));
        assert!(t.system_gesture(TouchPhase::Moved, 7, false), "il glisse vers le haut : toujours rien");
        assert!(!t.system_gesture(TouchPhase::Started, 8, false));
        assert!(!t.system_gesture(TouchPhase::Moved, 8, true), "posé ailleurs : il commande, même en passant par la zone");
        assert!(t.system_gesture(TouchPhase::Ended, 7, false));
        assert!(!t.system_gesture(TouchPhase::Moved, 7, false) && !t.system_gesture(TouchPhase::Ended, 8, true));
        // Sans bord sûr en bas (PC, iPhone à bouton) : aucune zone.
        set_gesture_zone(0.0, 0.0, 0.0);
        assert!(!in_gesture_zone((1266.0, 1169.0), ecran));
    }

    /// (v490) Les bords sûrs se lisent comme ils sont posés (bornés), une interface décalée voit
    /// son curseur depuis son coin, et le clavier d'Android efface par « \u{8} ».
    #[test]
    fn bords_surs_curseur_decale_et_effacement() {
        set_safe_insets([141.0, 0.0, 141.0, 63.0]);
        assert_eq!(safe_insets(), [141.0, 0.0, 141.0, 63.0]);
        set_safe_insets([f32::NAN, -5.0, 1.0e9, 10.0]);
        assert_eq!(safe_insets(), [0.0, 0.0, 4096.0, 10.0]);
        set_safe_insets([0.0; 4]);
        let mut i = Input::default();
        i.cursor = Some((200.0, 80.0));
        i.press(KeyCode::KeyA);
        let d = i.shifted(141.0, 30.0);
        assert_eq!(d.cursor, Some((59.0, 50.0)));
        assert!(d.pressed(KeyCode::KeyA) || d.held(KeyCode::KeyA), "le reste est le même");
        i.next_frame();
        i.soft_text("ab\u{8}");
        assert_eq!(i.text, "ab");
        assert!(i.held(KeyCode::Backspace), "effacer : la touche, pour cette image");
    }

    /// (v490) Un champ sous le clavier fait remonter l'interface juste assez pour le montrer ;
    /// un champ déjà au-dessus ne bouge rien ; sans clavier, rien.
    #[test]
    fn un_champ_sous_le_clavier_fait_remonter_l_interface() {
        // Écran de 1 080 de haut, clavier de 600 : on voit jusqu'à 480.
        assert_eq!(keyboard_shift(Some(500.0), 600.0, 1080.0, 20.0), 40.0);
        assert_eq!(keyboard_shift(Some(300.0), 600.0, 1080.0, 20.0), 0.0);
        assert_eq!(keyboard_shift(Some(1070.0), 600.0, 1080.0, 20.0), 600.0, "jamais plus que le clavier");
        assert_eq!(keyboard_shift(Some(900.0), 0.0, 1080.0, 20.0), 0.0);
        assert_eq!(keyboard_shift(None, 600.0, 1080.0, 20.0), 0.0);
        focused_field(120.0);
        focused_field(300.0);
        assert_eq!(take_focused_field(), Some(300.0));
        assert_eq!(take_focused_field(), None);
    }

    /// (v490) Les commandes tactiles du jeu passent par des touches tenues sur une copie des
    /// entrées : tenue, pressée seulement si on le demande ; la souris de même ; les doigts de
    /// l'image s'effacent à l'image suivante.
    #[test]
    fn des_entrees_tenues_pour_les_commandes_tactiles() {
        let mut i = Input::default();
        assert!(!i.keyboard_or_mouse_used());
        i.hold(KeyCode::KeyW, false);
        assert!(i.held(KeyCode::KeyW) && !i.pressed(KeyCode::KeyW));
        assert!(!i.keyboard_or_mouse_used(), "tenue sans être pressée : rien de neuf");
        i.hold(KeyCode::Space, true);
        assert!(i.held(KeyCode::Space) && i.pressed(KeyCode::Space));
        assert!(i.keyboard_or_mouse_used());
        i.hold_mouse(Mouse::Right, true);
        assert!(i.mouse_held(Mouse::Right) && i.mouse_pressed(Mouse::Right));
        i.hold_mouse(Mouse::Left, false);
        assert!(i.mouse_held(Mouse::Left) && !i.mouse_pressed(Mouse::Left));
        i.drop_mouse_buttons();
        assert!(!i.mouse_held(Mouse::Left) && !i.mouse_held(Mouse::Right));
        assert!(!i.mouse_pressed(Mouse::Right));
        i.fingers.push(Finger {
            id: 3,
            phase: FingerPhase::Down,
            pos: (10.0, 20.0),
        });
        i.next_frame();
        assert!(i.fingers.is_empty(), "les doigts d'une image ne restent pas à la suivante");
        assert!(i.held(KeyCode::Space) && !i.pressed(KeyCode::Space));
    }

    #[test]
    fn le_joystick_gauche_tient_les_touches_de_deplacement() {
        let mut t = TouchControls::default();
        let size = (1000.0, 500.0);
        let held = |t: &TouchControls| {
            t.held_move_keys()
                .iter()
                .filter(|(_, h)| *h)
                .map(|(k, _)| *k)
                .collect::<HashSet<_>>()
        };
        // Doigt posé à gauche, puis poussé vers le haut : avancer.
        t.handle(TouchPhase::Started, (200.0, 250.0), 1, size);
        assert!(held(&t).is_empty(), "rien tant qu'on reste dans la zone morte");
        t.handle(TouchPhase::Moved, (200.0, 200.0), 1, size);
        assert_eq!(held(&t), HashSet::from([KeyCode::KeyW]));
        // Poussé en bas à droite : reculer et aller à droite.
        t.handle(TouchPhase::Moved, (260.0, 310.0), 1, size);
        assert_eq!(held(&t), HashSet::from([KeyCode::KeyS, KeyCode::KeyD]));
        // Doigt levé : plus rien.
        t.handle(TouchPhase::Ended, (260.0, 310.0), 1, size);
        assert!(held(&t).is_empty());
    }

    /// (v477) La moitié droite : un glissé tourne la vue (`look`), une tape (peu de
    /// déplacement) donne un clic. Les deux doigts marchent en même temps.
    #[test]
    fn la_moitie_droite_vise_au_glisse_et_tire_a_la_tape() {
        let mut t = TouchControls::default();
        let size = (1000.0, 500.0);
        // Glissé : la vue tourne du déplacement, pas de tape au lever (trop bougé).
        t.handle(TouchPhase::Started, (800.0, 250.0), 2, size);
        let o = t.handle(TouchPhase::Moved, (830.0, 240.0), 2, size);
        assert_eq!(o.look, (30.0, -10.0));
        assert!(!o.look.0.is_nan());
        let end = t.handle(TouchPhase::Ended, (830.0, 240.0), 2, size);
        assert!(!end.tap, "un glissé n'est pas une tape");
        // Tape : posé et levé presque au même endroit → clic, aucune rotation.
        t.handle(TouchPhase::Started, (820.0, 300.0), 3, size);
        let tap = t.handle(TouchPhase::Ended, (823.0, 302.0), 3, size);
        assert!(tap.tap && tap.look == (0.0, 0.0));
    }

    /// (v477) Un doigt à gauche et un à droite en même temps : déplacement et vue à la fois
    /// (chacun garde son identifiant).
    #[test]
    fn deux_doigts_a_la_fois() {
        let mut t = TouchControls::default();
        let size = (1000.0, 500.0);
        t.handle(TouchPhase::Started, (200.0, 250.0), 10, size);
        t.handle(TouchPhase::Started, (800.0, 250.0), 11, size);
        t.handle(TouchPhase::Moved, (200.0, 180.0), 10, size); // gauche : avancer
        let o = t.handle(TouchPhase::Moved, (820.0, 250.0), 11, size); // droite : viser
        assert!(t.held_move_keys()[0].1, "avance (W) tenu");
        assert_eq!(o.look, (20.0, 0.0));
    }

    /// (v477) Dans une interface, un doigt est la souris : posé = curseur là et bouton enfoncé,
    /// glissé = le curseur suit, levé = bouton relâché.
    #[test]
    fn dans_une_interface_un_doigt_est_la_souris() {
        let mut t = TouchControls::default();
        let down = t.handle_ui(TouchPhase::Started, (300.0, 120.0), 1);
        assert_eq!((down.cursor, down.press, down.release), (Some((300.0, 120.0)), true, false));
        let mv = t.handle_ui(TouchPhase::Moved, (310.0, 125.0), 1);
        assert_eq!((mv.cursor, mv.press, mv.release), (Some((310.0, 125.0)), false, false));
        let up = t.handle_ui(TouchPhase::Ended, (310.0, 125.0), 1);
        assert!(up.release && !up.press);
    }

    /// (v477) Un second doigt fait défiler : 80 px vers le bas = deux crans vers le haut (le
    /// contenu suit le doigt).
    #[test]
    fn deux_doigts_font_defiler_les_listes() {
        let mut t = TouchControls::default();
        t.handle_ui(TouchPhase::Started, (300.0, 300.0), 1);
        t.handle_ui(TouchPhase::Started, (400.0, 300.0), 2);
        let s = t.handle_ui(TouchPhase::Moved, (400.0, 380.0), 2);
        assert_eq!(s.scroll, 2.0);
        assert!(s.cursor.is_none(), "le second doigt ne bouge pas le curseur");
    }

    /// (v477) Le tactile ne relâche que les touches qu'il a lui-même posées : une touche tenue
    /// au clavier d'une tablette (ici S) reste tenue quand le joystick est lâché.
    #[test]
    fn le_tactile_ne_relache_que_ses_touches() {
        let mut t = TouchControls::default();
        let mut held = HashSet::from([KeyCode::KeyS]);
        let size = (1000.0, 500.0);
        t.handle(TouchPhase::Started, (200.0, 250.0), 1, size);
        t.handle(TouchPhase::Moved, (200.0, 190.0), 1, size);
        t.sync_keys(&mut held);
        assert!(held.contains(&KeyCode::KeyW) && held.contains(&KeyCode::KeyS));
        t.handle(TouchPhase::Ended, (200.0, 190.0), 1, size);
        t.sync_keys(&mut held);
        assert_eq!(held, HashSet::from([KeyCode::KeyS]));
    }
}
