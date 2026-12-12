//! (v261) Le protocole entre le jeu et son navigateur : le même que celui de l'ancien
//! navigateur Chromium (`crates/browser`), pour que `screen.rs` n'ait rien à changer.
//!
//! **Entrée** (une commande par ligne, `<id>` = numéro de l'onglet) : `open <id> <adresse>`,
//! `close <id>`, `move|down|up <id> x y`, `wheel <id> x y dy`, `text <id> <texte>`,
//! `key <id> <nom>`, `blur <id>`, `eval <id> <javascript>`, `fps <id> <1..60>`,
//! `cote <id> <largeur> <hauteur>` (avant `open` : la recherche à côté d'un lecteur),
//! `volume 0 <0..100>`, `back <id>`, `forward <id>`, `quit`.
//!
//! **Sortie** : des enregistrements de 16 octets (étiquette, `id`, `a`, `b`) suivis de
//! leurs données : `MLBF` image BGRA `a` × `b`, `MLBK` champ de texte actif, `MLBS` état
//! de la page, `MLBW` défilement possible, `MLBH` pages précédente et suivante, `MLBX` page
//! refusée, `MLBO` ordre de la page, (v377) `MLBA` son de la vidéo (`a` : graves, médiums,
//! aigus, un octet chacun).

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::filtre::{self, Mode, Restreint};
use super::scripts;

/// Images par seconde au plus.
pub const MAX_FPS: i32 = 60;

/// Réglages passés par le jeu en ligne de commande.
#[derive(Debug, Clone)]
pub struct Options {
    pub width: i32,
    pub height: i32,
    /// Dossier de la session du navigateur (cookies, cache).
    pub cache: Option<PathBuf>,
    /// Le jeu veut savoir où la page peut défiler (`MLBW`).
    pub scroll: bool,
    pub fps: i32,
    pub filtre: Mode,
    /// Dossier des listes (`liste_noire.txt`, listes de l'UT1 du jour).
    pub listes: Option<PathBuf>,
    pub restreint: Restreint,
    /// Volume des sons au lancement, en pour cent.
    pub volume: i32,
    /// Solo : le site complet de YouTube, jamais le lecteur embarqué.
    pub site: bool,
    /// (v370) Aucune page de connexion à un compte (Google) : le contenu tout public et 12 ans
    /// (`--sans-compte`, voir `parental` du jeu).
    pub sans_compte: bool,
    /// (v444) Le nom de la carte graphique où le jeu dessine (`--carte-du-jeu`) : la capture
    /// des pages et Edge vont sur une autre, s'il y en a une (`win::carte_de_la_capture`).
    pub carte_du_jeu: Option<String>,
}

impl Options {
    pub fn parse(args: impl Iterator<Item = String>) -> Self {
        let mut o = Options {
            width: 1280,
            height: 720,
            cache: None,
            scroll: false,
            fps: 30,
            filtre: Mode::Noire,
            listes: None,
            restreint: Restreint::Non,
            volume: 50,
            site: false,
            sans_compte: false,
            carte_du_jeu: None,
        };
        let mut args = args.peekable();
        while let Some(a) = args.next() {
            let mut value = || args.next().unwrap_or_default();
            match a.as_str() {
                "--width" => o.width = value().parse().unwrap_or(o.width).clamp(64, 3840),
                "--height" => o.height = value().parse().unwrap_or(o.height).clamp(64, 2160),
                "--cache" => o.cache = Some(PathBuf::from(value())),
                "--scroll" => o.scroll = true,
                "--fps" => o.fps = value().parse().unwrap_or(o.fps).clamp(1, MAX_FPS),
                "--filtre" => o.filtre = Mode::from_name(&value()).unwrap_or(o.filtre),
                "--listes" => o.listes = Some(PathBuf::from(value())),
                "--site-complet" => o.site = true,
                "--sans-compte" => o.sans_compte = true,
                "--volume" => o.volume = value().parse().unwrap_or(o.volume).clamp(0, 100),
                "--carte-du-jeu" => {
                    let c: String = value().chars().filter(|c| !c.is_control()).take(128).collect();
                    o.carte_du_jeu = Some(c).filter(|c| !c.trim().is_empty());
                }
                "--restreint" => {
                    o.restreint = Restreint::from_name(&value()).unwrap_or(o.restreint)
                }
                _ => {}
            }
        }
        o
    }
}

/// (v444) Le même nom de carte, à la casse et aux espaces près (le jeu le tient de wgpu, qui
/// le prend aussi à DirectX ; l'un peut contenir l'autre, comme pour `gpu_report`).
pub fn meme_carte(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim().to_lowercase(), b.trim().to_lowercase());
    !a.is_empty() && !b.is_empty() && (a == b || a.contains(&b) || b.contains(&a))
}

/// (v444) L'option de Chromium qui met son processus graphique sur la carte `luid` (LUID de
/// DirectX : 32 bits hauts signés, puis 32 bits bas, en décimal : `ui/gl/gl_display.cc`).
pub fn option_carte(luid: i64) -> String {
    format!("--use-adapter-luid={},{}", (luid >> 32) as i32, luid as u32)
}

/// (v444) La souris d'un onglet, par le protocole des outils de développement
/// (`Input.dispatchMouseEvent`) et non plus par `SendMouseInput` : « la touche Maj me bloque pour
/// mettre pause sur une vidéo YouTube, ou le défilement dans la playlist » (Viendax, 5 décembre ;
/// chez lui, Maj est « courir »). Les évènements de `SendMouseInput` prennent les touches Maj,
/// Ctrl et Alt à l'état du clavier de Windows (Chromium : `GetModifiersFromKeyState`), tenues pour
/// le jeu : Maj + clic n'était pas un clic pour la page, Maj + molette la faisait défiler de côté,
/// Ctrl + molette l'aurait agrandie. Ici, aucune touche n'est jamais tenue (`modifiers` 0). Mêmes
/// points (pixels de la page : `SetRasterizationScale(1.0)`), même bouton gauche tenu pour un
/// glisser, les clics rapprochés comptés comme Windows (double clic : 500 ms et 4 pixels), une
/// encoche de molette de 100 pixels comme Chromium sous Windows.
#[derive(Debug, Default)]
pub struct Souris {
    /// Le bouton gauche est tenu (un glisser : les déplacements le disent).
    gauche: bool,
    /// Le dernier appui : quand, où, et le combientième clic rapproché.
    appui: Option<(Instant, i32, i32, u32)>,
}

/// (v444) Deux appuis à moins de tant et de tant de pixels : un double clic (comme Windows).
const DOUBLE_CLIC: Duration = Duration::from_millis(500);
const DOUBLE_CLIC_PX: i32 = 4;

impl Souris {
    /// Un déplacement vers (`x`, `y`).
    pub fn bouge(&self, x: i32, y: i32) -> String {
        let (bouton, boutons) = if self.gauche { ("left", 1) } else { ("none", 0) };
        format!(
            r#"{{"type":"mouseMoved","x":{x},"y":{y},"modifiers":0,"button":"{bouton}","buttons":{boutons},"pointerType":"mouse"}}"#
        )
    }

    /// L'appui du bouton gauche en (`x`, `y`) à `maintenant`.
    pub fn appuie(&mut self, x: i32, y: i32, maintenant: Instant) -> String {
        let n = match self.appui {
            Some((t, px, py, n))
                if maintenant.duration_since(t) <= DOUBLE_CLIC
                    && (x - px).abs() <= DOUBLE_CLIC_PX
                    && (y - py).abs() <= DOUBLE_CLIC_PX =>
            {
                (n % 3) + 1
            }
            _ => 1,
        };
        self.appui = Some((maintenant, x, y, n));
        self.gauche = true;
        format!(
            r#"{{"type":"mousePressed","x":{x},"y":{y},"modifiers":0,"button":"left","buttons":1,"clickCount":{n},"pointerType":"mouse"}}"#
        )
    }

    /// Le relâchement du bouton gauche en (`x`, `y`).
    pub fn relache(&mut self, x: i32, y: i32) -> String {
        self.gauche = false;
        let n = self.appui.map_or(1, |a| a.3);
        format!(
            r#"{{"type":"mouseReleased","x":{x},"y":{y},"modifiers":0,"button":"left","buttons":0,"clickCount":{n},"pointerType":"mouse"}}"#
        )
    }

    /// La molette en (`x`, `y`) : `dy` en unités de Windows (120 par encoche, positif vers le
    /// haut de la page, comme pour `SendMouseInput`).
    pub fn molette(&self, x: i32, y: i32, dy: i32) -> String {
        let px = -(f64::from(dy) * 100.0 / 120.0);
        let boutons = i32::from(self.gauche);
        format!(
            r#"{{"type":"mouseWheel","x":{x},"y":{y},"modifiers":0,"buttons":{boutons},"deltaX":0,"deltaY":{px},"pointerType":"mouse"}}"#
        )
    }
}

/// Commande du jeu.
#[derive(Debug, PartialEq)]
pub enum Cmd {
    Open(u32, String),
    Close(u32),
    Move(u32, i32, i32),
    Down(u32, i32, i32),
    Up(u32, i32, i32),
    Wheel(u32, i32, i32, i32),
    Text(u32, String),
    Key(u32, String),
    Blur(u32),
    /// (v395) L'onglet reprend le focus du navigateur (`MoveFocus`), sans toucher au focus de
    /// Windows (le jeu le garde) : un clic dans le volet le lui avait pris, et le navigateur
    /// refusait alors le plein écran à la page de l'écran.
    Focus(u32),
    /// (v397) Un double clic de la souris au milieu du lecteur de la page (`scripts::LECTEUR_JS`),
    /// comme le joueur : le plein écran de YouTube.
    Double(u32),
    /// (v400) `recapture <id>` : la capture de l'onglet est recréée (sa vidéo joue, mais il
    /// n'en vient plus d'image).
    Recapture(u32),
    Eval(u32, String),
    Fps(u32, i32),
    Cote(u32, i32, i32),
    /// (v293) Largeur de mise en page de l'onglet (pixels) : plus étroite que l'onglet, la
    /// page se met en page dans sa partie gauche (le volet est à côté) ; sa largeur entière
    /// (ou 0) rend la normale.
    Largeur(u32, i32),
    Volume(i32),
    Back(u32),
    Forward(u32),
    Quit,
}

pub fn parse_cmd(line: &str) -> Option<Cmd> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.trim() == "quit" {
        return Some(Cmd::Quit);
    }
    let (word, rest) = line.split_once(' ')?;
    let (id, rest) = match rest.split_once(' ') {
        Some((id, rest)) => (id, rest),
        None => (rest, ""),
    };
    let id: u32 = id.parse().ok()?;
    let mut nums = rest.split_whitespace().map(|n| n.parse::<i32>().ok());
    let mut num = || nums.next().flatten();
    Some(match word {
        "open" => Cmd::Open(id, rest.trim().to_string()),
        "close" => Cmd::Close(id),
        "move" => Cmd::Move(id, num()?, num()?),
        "down" => Cmd::Down(id, num()?, num()?),
        "up" => Cmd::Up(id, num()?, num()?),
        "wheel" => Cmd::Wheel(id, num()?, num()?, num()?),
        "text" => Cmd::Text(id, rest.to_string()),
        "key" => Cmd::Key(id, rest.trim().to_string()),
        "blur" => Cmd::Blur(id),
        "focus" => Cmd::Focus(id),
        "double" => Cmd::Double(id),
        "recapture" => Cmd::Recapture(id),
        "eval" => Cmd::Eval(id, rest.to_string()),
        "fps" => Cmd::Fps(id, num()?),
        "cote" => Cmd::Cote(id, num()?, num()?),
        "largeur" => Cmd::Largeur(id, num()?),
        "volume" => Cmd::Volume(num()?),
        "back" => Cmd::Back(id),
        "forward" => Cmd::Forward(id),
        _ => return None,
    })
}

/// Une touche nommée, pour le protocole des outils de développement de Chromium
/// (`Input.dispatchKeyEvent`) : code de touche Windows, nom, code, texte produit, la
/// commande d'édition qui va avec un raccourci (`selectAll`, `paste`…), et les touches de
/// modification tenues (CDP : Alt 1, Ctrl 2, Meta 4, Maj 8). Le clavier passe par là : il
/// marche sans que la fenêtre du navigateur ait le focus de Windows (c'est le jeu qui l'a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touche {
    pub vk: i32,
    pub key: &'static str,
    pub code: &'static str,
    pub text: Option<&'static str>,
    pub command: Option<&'static str>,
    pub modifiers: i32,
}

const CTRL: i32 = 2;
const MAJ: i32 = 8;

/// (v494) Les lettres et les chiffres qu'une page peut recevoir seuls (`char:<c>`) : leur
/// `key` et leur `code`.
const CARACTERES: [(&str, &str); 36] = [
    ("a", "KeyA"),
    ("b", "KeyB"),
    ("c", "KeyC"),
    ("d", "KeyD"),
    ("e", "KeyE"),
    ("f", "KeyF"),
    ("g", "KeyG"),
    ("h", "KeyH"),
    ("i", "KeyI"),
    ("j", "KeyJ"),
    ("k", "KeyK"),
    ("l", "KeyL"),
    ("m", "KeyM"),
    ("n", "KeyN"),
    ("o", "KeyO"),
    ("p", "KeyP"),
    ("q", "KeyQ"),
    ("r", "KeyR"),
    ("s", "KeyS"),
    ("t", "KeyT"),
    ("u", "KeyU"),
    ("v", "KeyV"),
    ("w", "KeyW"),
    ("x", "KeyX"),
    ("y", "KeyY"),
    ("z", "KeyZ"),
    ("0", "Digit0"),
    ("1", "Digit1"),
    ("2", "Digit2"),
    ("3", "Digit3"),
    ("4", "Digit4"),
    ("5", "Digit5"),
    ("6", "Digit6"),
    ("7", "Digit7"),
    ("8", "Digit8"),
    ("9", "Digit9"),
];

/// (v353) `nom` sans ses préfixes `ctrl+` et `shift+` (dans cet ordre, comme les écrit le
/// jeu), et ce qu'ils valent pour le protocole.
fn modificateurs(nom: &str) -> (i32, &str) {
    let mut m = 0;
    let mut reste = nom;
    if let Some(r) = reste.strip_prefix("ctrl+") {
        m |= CTRL;
        reste = r;
    }
    if let Some(r) = reste.strip_prefix("shift+") {
        m |= MAJ;
        reste = r;
    }
    (m, reste)
}

pub fn key_event(name: &str) -> Option<Touche> {
    let t = |vk, key, code, text, command, modifiers| Touche { vk, key, code, text, command, modifiers };
    // Ctrl + lettre : les raccourcis d'édition (seulement avec Ctrl).
    let lettre = match name {
        "ctrl+a" => Some((0x41, "a", "KeyA", "selectAll")),
        "ctrl+c" => Some((0x43, "c", "KeyC", "copy")),
        "ctrl+v" => Some((0x56, "v", "KeyV", "paste")),
        "ctrl+x" => Some((0x58, "x", "KeyX", "cut")),
        "ctrl+y" => Some((0x59, "y", "KeyY", "redo")),
        "ctrl+z" => Some((0x5A, "z", "KeyZ", "undo")),
        _ => None,
    };
    if let Some((vk, key, code, c)) = lettre {
        return Some(t(vk, key, code, None, Some(c), CTRL));
    }
    // (v354) « F » seul, sans texte (rien ne s'écrit) : le raccourci de YouTube qui met la
    // vidéo en plein écran, que le jeu appuie à la place du joueur.
    if name == "f" {
        return Some(t(0x46, "f", "KeyF", None, None, 0));
    }
    // (v494) La télé en plein écran, hors d'un champ de texte : une lettre ou un chiffre seul
    // (`char:k`) et Espace (`space`), sans texte comme « F » : les raccourcis de la page (K, J,
    // L, M, les chiffres de YouTube ; Espace fait défiler une page).
    if name == "space" {
        return Some(t(0x20, " ", "Space", None, None, 0));
    }
    if let Some(c) = name.strip_prefix("char:") {
        let (key, code) = CARACTERES.iter().find(|x| x.0 == c)?;
        return Some(t(
            i32::from(key.as_bytes()[0].to_ascii_uppercase()),
            key,
            code,
            None,
            None,
            0,
        ));
    }
    // (v353) Les touches de déplacement et d'effacement, avec Ctrl et Maj : sélectionner au
    // clavier (Maj + flèche), aller d'un mot à l'autre (Ctrl + flèche), les deux (Ctrl + Maj),
    // jusqu'au début ou à la fin (Origine, Fin), effacer un mot (Ctrl + Retour arrière).
    // Chacune avec la commande d'édition de Chromium qui va avec ; une que la page ne connaît
    // pas laisse faire Chromium, qui lit les touches de modification.
    let (m, base) = modificateurs(name);
    let c = |aucun: Option<&'static str>, maj: &'static str, ctrl: &'static str, deux: &'static str| match m {
        0 => aucun,
        MAJ => Some(maj),
        CTRL => Some(ctrl),
        _ => Some(deux),
    };
    Some(match base {
        "back" => t(0x08, "Backspace", "Backspace", None, (m & CTRL != 0).then_some("deleteWordBackward"), m),
        "tab" if m & CTRL == 0 => t(0x09, "Tab", "Tab", None, None, m),
        "enter" if m & CTRL == 0 => t(0x0D, "Enter", "Enter", Some("\r"), None, m),
        "end" => t(0x23, "End", "End", None, c(None, "moveToEndOfLineAndModifySelection", "moveToEndOfDocument", "moveToEndOfDocumentAndModifySelection"), m),
        "home" => t(0x24, "Home", "Home", None, c(None, "moveToBeginningOfLineAndModifySelection", "moveToBeginningOfDocument", "moveToBeginningOfDocumentAndModifySelection"), m),
        "left" => t(0x25, "ArrowLeft", "ArrowLeft", None, c(None, "moveLeftAndModifySelection", "moveWordLeft", "moveWordLeftAndModifySelection"), m),
        "up" => t(0x26, "ArrowUp", "ArrowUp", None, c(None, "moveUpAndModifySelection", "moveParagraphBackward", "moveParagraphBackwardAndModifySelection"), m),
        "right" => t(0x27, "ArrowRight", "ArrowRight", None, c(None, "moveRightAndModifySelection", "moveWordRight", "moveWordRightAndModifySelection"), m),
        "down" => t(0x28, "ArrowDown", "ArrowDown", None, c(None, "moveDownAndModifySelection", "moveParagraphForward", "moveParagraphForwardAndModifySelection"), m),
        "delete" => t(0x2E, "Delete", "Delete", None, (m & CTRL != 0).then_some("deleteWordForward"), m),
        // (v492) Échap, seul : en plein écran, la télé le laisse à la page (« Échap sert pour
        // sortir du plein écran dans une vidéo, par exemple : tu la laisses au navigateur »).
        "escape" if m == 0 => t(0x1B, "Escape", "Escape", None, None, 0),
        _ => return None,
    })
}

/// Les deux appels `Input.dispatchKeyEvent` (appui, relâchement) d'une touche nommée, en
/// JSON.
pub fn key_json(name: &str) -> Option<[String; 2]> {
    let Touche { vk, key, code, text, command, modifiers } = key_event(name)?;
    let esc = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    let mut down = format!(
        "{{\"type\":\"{}\",\"windowsVirtualKeyCode\":{vk},\"nativeVirtualKeyCode\":{vk},\"key\":{},\"code\":{},\"modifiers\":{modifiers}",
        if text.is_some() { "keyDown" } else { "rawKeyDown" },
        esc(key),
        esc(code)
    );
    if let Some(t) = text {
        down.push_str(&format!(",\"text\":{0},\"unmodifiedText\":{0}", esc(t)));
    }
    if let Some(c) = command {
        down.push_str(&format!(",\"commands\":[{}]", esc(c)));
    }
    down.push('}');
    let up = format!(
        "{{\"type\":\"keyUp\",\"windowsVirtualKeyCode\":{vk},\"nativeVirtualKeyCode\":{vk},\"key\":{},\"code\":{},\"modifiers\":{modifiers}}}",
        esc(key),
        esc(code)
    );
    Some([down, up])
}

/// Ce qui attend d'être envoyé au jeu : la dernière image de chaque onglet (les images
/// arrivées pendant un envoi remplacent la précédente) et les évènements, dans l'ordre.
#[derive(Default)]
pub struct Outbox {
    pub frames: HashMap<u32, (u32, u32, Vec<u8>)>,
    pub events: VecDeque<([u8; 4], u32, u32, Vec<u8>)>,
    pub closed: bool,
    /// Images par seconde envoyées au plus, par onglet.
    pub fps: HashMap<u32, i32>,
}

pub type Shared = Arc<(Mutex<Outbox>, Condvar)>;

pub fn push_event(out: &Shared, tag: [u8; 4], id: u32, a: u32, data: Vec<u8>) {
    let (lock, cv) = &**out;
    if let Ok(mut o) = lock.lock() {
        o.events.push_back((tag, id, a, data));
        cv.notify_one();
    }
}

pub fn push_frame(out: &Shared, id: u32, w: u32, h: u32, px: Vec<u8>) {
    let (lock, cv) = &**out;
    if let Ok(mut o) = lock.lock() {
        o.frames.insert(id, (w, h, px));
        cv.notify_one();
    }
}

/// L'onglet `id` voudrait-il une image maintenant ? (Pas plus de ses images par seconde :
/// inutile de copier une image de la carte graphique pour rien.)
pub fn frame_due(out: &Shared, id: u32, last: Option<Instant>) -> bool {
    let fps = out
        .0
        .lock()
        .ok()
        .and_then(|o| o.fps.get(&id).copied())
        .unwrap_or(MAX_FPS)
        .clamp(1, MAX_FPS);
    let gap = Duration::from_secs_f64(1.0 / f64::from(fps)).saturating_sub(Duration::from_micros(1500));
    last.is_none_or(|t| t.elapsed() >= gap)
}

/// Envoie au jeu les évènements puis les images, au fur et à mesure, chaque onglet à ses
/// images par seconde. Le jeu ne lit plus (il est fermé) : ce programme s'arrête.
pub fn send_out(out: Shared) {
    send_out_to(out, std::io::stdout().lock());
    std::process::exit(0);
}

/// (v502) Pareil, dans `w` (le tuyau vers le jeu, sur Android : le navigateur y est dans le jeu
/// même) ; rend la main quand `w` ne prend plus rien ou que la boîte est fermée.
pub fn send_out_to<W: Write>(out: Shared, mut w: W) {
    let (lock, cv) = &*out;
    let header = |w: &mut W, tag: &[u8; 4], id: u32, a: u32, b: u32| {
        w.write_all(tag)?;
        w.write_all(&id.to_le_bytes())?;
        w.write_all(&a.to_le_bytes())?;
        w.write_all(&b.to_le_bytes())
    };
    let mut last: HashMap<u32, Instant> = HashMap::new();
    loop {
        let (events, frames) = {
            let Ok(mut o) = lock.lock() else { return };
            let due = |o: &Outbox, last: &HashMap<u32, Instant>| -> (Vec<u32>, Option<Duration>) {
                let now = Instant::now();
                let mut ids = Vec::new();
                let mut wait: Option<Duration> = None;
                for id in o.frames.keys() {
                    let fps = o.fps.get(id).copied().unwrap_or(MAX_FPS).clamp(1, MAX_FPS);
                    let gap = Duration::from_secs_f64(1.0 / f64::from(fps))
                        .saturating_sub(Duration::from_micros(1500));
                    match last.get(id).map(|t| *t + gap) {
                        Some(next) if next > now => {
                            let w = next - now;
                            wait = Some(wait.map_or(w, |x| x.min(w)));
                        }
                        _ => ids.push(*id),
                    }
                }
                (ids, wait)
            };
            let ids = loop {
                if o.closed {
                    return;
                }
                let (ids, wait) = due(&o, &last);
                if !ids.is_empty() || !o.events.is_empty() {
                    break ids;
                }
                o = match wait {
                    Some(w) => match cv.wait_timeout(o, w) {
                        Ok((o, _)) => o,
                        Err(_) => return,
                    },
                    None => match cv.wait(o) {
                        Ok(o) => o,
                        Err(_) => return,
                    },
                };
            };
            let frames: Vec<(u32, (u32, u32, Vec<u8>))> = ids
                .into_iter()
                .filter_map(|id| o.frames.remove(&id).map(|f| (id, f)))
                .collect();
            (std::mem::take(&mut o.events), frames)
        };
        let now = Instant::now();
        for (id, _) in &frames {
            last.insert(*id, now);
        }
        last.retain(|_, t| now.duration_since(*t) < Duration::from_secs(10));
        let mut sent: std::io::Result<()> = Ok(());
        for (tag, id, a, data) in events {
            sent = sent
                .and_then(|_| header(&mut w, &tag, id, a, 0))
                .and_then(|_| w.write_all(&data));
        }
        for (id, (fw, fh, pixels)) in frames {
            sent = sent
                .and_then(|_| header(&mut w, b"MLBF", id, fw, fh))
                .and_then(|_| w.write_all(&pixels));
        }
        if sent.and_then(|_| w.flush()).is_err() {
            // Le jeu ne lit plus : il est fermé.
            return;
        }
    }
}

/// (v261) Un message d'une page (`chrome.webview.postMessage`) : ce qu'il faut dire au jeu.
#[derive(Debug, PartialEq)]
pub enum Message {
    Focus(bool),
    Scroll(u32),
    Diag(String),
    Ordre(String),
    Pub(bool),
    State(String),
    /// (v377) Le son de la vidéo : graves, médiums, aigus (0 … 255 chacun), rangés dans un
    /// nombre (octets 0, 1, 2).
    Son(u32),
}

pub fn parse_message(text: &str) -> Option<Message> {
    if let Some(v) = text.strip_prefix("__minelib_focus__") {
        Some(Message::Focus(v == "1"))
    } else if let Some(v) = text.strip_prefix("__minelib_scroll__") {
        Some(Message::Scroll(v.trim().parse::<u32>().unwrap_or(0) & 3))
    } else if let Some(d) = text.strip_prefix("__minelib_diag__") {
        Some(Message::Diag(d.chars().take(300).collect()))
    } else if let Some(o) = text.strip_prefix("__minelib_ordre__") {
        (o.len() <= 512).then(|| Message::Ordre(o.to_string()))
    } else if let Some(v) = text.strip_prefix("__minelib_pub__") {
        Some(Message::Pub(v.trim() == "1"))
    } else if let Some(s) = text.strip_prefix("__minelib_state__") {
        (s.len() <= 1 << 16).then(|| Message::State(s.to_string()))
    } else if let Some(s) = text.strip_prefix("__minelib_son__") {
        let mut bands = s.split(',').map(|v| v.trim().parse::<u32>().ok().filter(|v| *v <= 255));
        match (bands.next(), bands.next(), bands.next(), bands.next()) {
            (Some(Some(b)), Some(Some(m)), Some(Some(t)), None) => {
                Some(Message::Son(b | m << 8 | t << 16))
            }
            _ => None,
        }
    } else {
        None
    }
}

/// (v502) Un message des scripts d'une page (`window.chrome.webview.postMessage`) : ce qu'il faut
/// dire au jeu. `source` : l'adresse de la page principale qui l'a envoyé (un ordre ne compte que
/// d'une page de confiance) ; `pubs` : une pub joue dans le lecteur de l'onglet ; `journal` :
/// pour le journal du navigateur. Le même pour Edge (`win.rs`) et Android (`android.rs`) : avant,
/// dans `win.rs`.
pub fn message_vers_jeu(
    id: u32,
    texte: &str,
    source: &str,
    out: &Shared,
    pubs: &mut HashMap<u32, bool>,
    journal: &dyn Fn(&str),
) {
    let Some(m) = parse_message(texte) else {
        return;
    };
    match m {
        Message::Focus(on) => push_event(out, *b"MLBK", id, u32::from(on), Vec::new()),
        Message::Scroll(f) => push_event(out, *b"MLBW", id, f, Vec::new()),
        Message::Diag(d) => journal(&d),
        Message::Ordre(o) => {
            // (v253) Seulement de la page du lecteur ou du site de YouTube.
            // (v265) Et de Vimeo, de Dailymotion (recherche à côté, clic sur une vidéo) ;
            // (v284) et de Google (la recherche de Vimeo passe par lui).
            let de_confiance = filtre::est_lecteur(source)
                || scripts::est(source, scripts::VOLET)
                || filtre::hote(source).is_some_and(|h| {
                    matches!(
                        h.as_str(),
                        "www.youtube.com"
                            | "youtube.com"
                            | "m.youtube.com"
                            | "vimeo.com"
                            | "www.vimeo.com"
                            | "www.dailymotion.com"
                            | "dailymotion.com"
                            | "www.google.com"
                            | "www.google.fr"
                    )
                });
            if de_confiance {
                push_event(out, *b"MLBO", id, o.len() as u32, o.into_bytes());
            }
        }
        Message::Pub(on) => {
            if filtre::est_lecteur(source) {
                pubs.insert(id, on);
            }
        }
        // (v377) Le son de la vidéo (machines de soirée) : tel quel au jeu.
        Message::Son(bandes) => push_event(out, *b"MLBA", id, bandes, Vec::new()),
        Message::State(s) => {
            // (v210) Une pub dans le cadre du lecteur : la page le dit au jeu.
            let s = if pubs.get(&id).copied().unwrap_or(false) {
                s.replace("\"a\":false", "\"a\":true")
            } else {
                s
            };
            push_event(out, *b"MLBS", id, s.len() as u32, s.into_bytes());
        }
    }
}

/// L'heure UTC, pour le journal.
pub fn heure() -> String {
    let s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let ms = s % 1000;
    let sec = (s / 1000) % 60;
    let min = (s / 60_000) % 60;
    let h = (s / 3_600_000) % 24;
    format!("{h:02}:{min:02}:{sec:02}.{ms:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_commandes_du_jeu() {
        assert_eq!(parse_cmd("move 3 10 20"), Some(Cmd::Move(3, 10, 20)));
        assert_eq!(parse_cmd("wheel 3 5 6 -120"), Some(Cmd::Wheel(3, 5, 6, -120)));
        assert_eq!(parse_cmd("cote 9 464 720"), Some(Cmd::Cote(9, 464, 720)));
        assert_eq!(parse_cmd("largeur 9 928"), Some(Cmd::Largeur(9, 928)));
        // (v395) Le focus du navigateur rendu à un onglet (avant l'appui sur F).
        assert_eq!(parse_cmd("focus 9"), Some(Cmd::Focus(9)));
        // (v397) Le double clic sur le lecteur.
        assert_eq!(parse_cmd("double 9"), Some(Cmd::Double(9)));
        assert_eq!(parse_cmd("recapture 4"), Some(Cmd::Recapture(4)));
        assert_eq!(
            parse_cmd("open 7 https://www.youtube.com/watch?v=x"),
            Some(Cmd::Open(7, "https://www.youtube.com/watch?v=x".into()))
        );
        assert_eq!(parse_cmd("text 7 chat  qui joue"), Some(Cmd::Text(7, "chat  qui joue".into())));
        assert_eq!(parse_cmd("volume 0 40"), Some(Cmd::Volume(40)));
        assert_eq!(parse_cmd("quit"), Some(Cmd::Quit));
        assert_eq!(parse_cmd("move 3 1"), None);
        assert_eq!(parse_cmd("inconnu 1"), None);
    }

    #[test]
    fn les_touches_deviennent_des_evenements_du_protocole() {
        let [down, up] = key_json("ctrl+v").unwrap();
        let d: serde_json::Value = serde_json::from_str(&down).unwrap();
        assert_eq!(d["type"], "rawKeyDown");
        assert_eq!(d["modifiers"], 2);
        assert_eq!(d["commands"][0], "paste");
        let u: serde_json::Value = serde_json::from_str(&up).unwrap();
        assert_eq!(u["type"], "keyUp");
        let [enter, _] = key_json("enter").unwrap();
        let e: serde_json::Value = serde_json::from_str(&enter).unwrap();
        assert_eq!((e["type"].as_str(), e["text"].as_str()), (Some("keyDown"), Some("\r")));
        assert!(key_json("f5").is_none());
        // (v353) Sélectionner au clavier : Maj, Ctrl, les deux, avec leurs commandes.
        let j = |n: &str| -> serde_json::Value { serde_json::from_str(&key_json(n).unwrap()[0]).unwrap() };
        let e = j("shift+left");
        assert_eq!((e["modifiers"].as_i64(), e["commands"][0].as_str()), (Some(8), Some("moveLeftAndModifySelection")));
        let e = j("ctrl+right");
        assert_eq!((e["modifiers"].as_i64(), e["commands"][0].as_str()), (Some(2), Some("moveWordRight")));
        let e = j("ctrl+shift+left");
        assert_eq!((e["modifiers"].as_i64(), e["commands"][0].as_str()), (Some(10), Some("moveWordLeftAndModifySelection")));
        assert_eq!(j("shift+home")["commands"][0], "moveToBeginningOfLineAndModifySelection");
        assert_eq!(j("ctrl+shift+end")["commands"][0], "moveToEndOfDocumentAndModifySelection");
        assert_eq!(j("ctrl+back")["commands"][0], "deleteWordBackward");
        assert_eq!(j("ctrl+delete")["commands"][0], "deleteWordForward");
        // Sans touche de modification : la touche seule, comme avant.
        let e = j("left");
        assert_eq!(e["modifiers"], 0);
        assert!(e.get("commands").is_none());
        // Maj + Tab : le champ d'avant (Chromium s'en charge, sans commande).
        let e = j("shift+tab");
        assert_eq!(e["modifiers"], 8);
        assert!(e.get("commands").is_none());
        assert!(key_json("ctrl+tab").is_none() && key_json("shift+z").is_none());
        // (v492) Échap, seul : la télé en plein écran le laisse à la page.
        let e = j("escape");
        assert_eq!(
            (e["key"].as_str(), e["windowsVirtualKeyCode"].as_i64(), e["modifiers"].as_i64()),
            (Some("Escape"), Some(27), Some(0))
        );
        assert!(e.get("text").is_none() && e.get("commands").is_none());
        assert!(key_json("ctrl+escape").is_none() && key_json("shift+escape").is_none());
        // (v494) Une lettre, un chiffre, Espace, seuls : sans texte, comme F.
        let e = j("char:k");
        assert_eq!(
            (
                e["type"].as_str(),
                e["key"].as_str(),
                e["code"].as_str(),
                e["windowsVirtualKeyCode"].as_i64()
            ),
            (Some("rawKeyDown"), Some("k"), Some("KeyK"), Some(0x4B))
        );
        assert!(e.get("text").is_none());
        let e = j("char:7");
        assert_eq!(
            (e["code"].as_str(), e["windowsVirtualKeyCode"].as_i64()),
            (Some("Digit7"), Some(0x37))
        );
        let e = j("space");
        assert_eq!(
            (
                e["key"].as_str(),
                e["code"].as_str(),
                e["windowsVirtualKeyCode"].as_i64()
            ),
            (Some(" "), Some("Space"), Some(32))
        );
        assert_eq!(j("char:f"), j("f"));
        for refuse in [
            "char:",
            "char:é",
            "char:ab",
            "char:K",
            "char:/",
            "ctrl+char:k",
        ] {
            assert!(key_json(refuse).is_none(), "{refuse}");
        }
        // (v354) F seul : un appui sans texte (le raccourci de YouTube), rien ne s'écrit.
        let e = j("f");
        assert_eq!((e["type"].as_str(), e["key"].as_str(), e["modifiers"].as_i64()), (Some("rawKeyDown"), Some("f"), Some(0)));
        assert!(e.get("text").is_none());
    }

    #[test]
    fn lit_les_messages_des_pages() {
        assert_eq!(parse_message("__minelib_focus__1"), Some(Message::Focus(true)));
        // (v377) Le son d'une vidéo : trois bandes de 0 à 255, rien d'autre.
        assert_eq!(parse_message("__minelib_son__200,120,7"), Some(Message::Son(200 | 120 << 8 | 7 << 16)));
        assert_eq!(parse_message("__minelib_son__0,0,0"), Some(Message::Son(0)));
        for bad in ["__minelib_son__", "__minelib_son__1,2", "__minelib_son__1,2,3,4", "__minelib_son__1,256,3", "__minelib_son__a,b,c"] {
            assert_eq!(parse_message(bad), None, "{bad}");
        }
        assert_eq!(parse_message("__minelib_scroll__7"), Some(Message::Scroll(3)));
        assert_eq!(
            parse_message(r#"__minelib_ordre__{"clic":"abc"}"#),
            Some(Message::Ordre(r#"{"clic":"abc"}"#.into()))
        );
        assert_eq!(parse_message(&format!("__minelib_ordre__{}", "x".repeat(600))), None);
        assert_eq!(parse_message("bonjour"), None);
    }

    #[test]
    fn lit_les_options() {
        let o = Options::parse(
            ["--width", "1280", "--cache", "C:/x", "--scroll", "--site-complet", "--volume", "30"]
                .iter()
                .map(|s| s.to_string()),
        );
        assert!(o.scroll && o.site);
        assert_eq!(o.volume, 30);
        assert_eq!(o.cache, Some(PathBuf::from("C:/x")));
        assert_eq!(o.carte_du_jeu, None, "sans la carte du jeu (un jeu d'avant) : la règle de la v437");
    }

    /// (v444) Le jeu dit au navigateur sur quelle carte il dessine (son nom) : la capture et Edge
    /// vont sur une autre (`win::carte_de_la_capture`).
    #[test]
    fn lit_la_carte_du_jeu() {
        let o = Options::parse(
            ["--carte-du-jeu", "NVIDIA GeForce RTX 2060", "--volume", "30"]
                .iter()
                .map(|s| s.to_string()),
        );
        assert_eq!(o.carte_du_jeu.as_deref(), Some("NVIDIA GeForce RTX 2060"));
        assert_eq!(o.volume, 30);
        let vide = Options::parse(["--carte-du-jeu", "  "].iter().map(|s| s.to_string()));
        assert_eq!(vide.carte_du_jeu, None);
    }

    /// (v444) La carte du jeu reconnue par son nom (wgpu et DirectX le donnent pareil, à la casse
    /// et aux espaces près) ; une autre carte, non. Et l'option de Chromium pour la carte d'Edge :
    /// les 32 bits hauts du LUID signés, les bas sans signe, en décimal (`ui/gl/gl_display.cc`).
    #[test]
    fn reconnait_la_carte_du_jeu_et_donne_celle_d_edge() {
        assert!(meme_carte("NVIDIA GeForce RTX 2060", "nvidia geforce rtx 2060 "));
        assert!(meme_carte("NVIDIA GeForce RTX 4050 Laptop GPU", "NVIDIA GeForce RTX 4050 Laptop GPU"));
        assert!(!meme_carte("Intel(R) HD Graphics 630", "NVIDIA GeForce RTX 2060"));
        assert!(!meme_carte("", "NVIDIA GeForce RTX 2060"));
        assert!(!meme_carte("Intel(R) HD Graphics 630", ""));
        assert_eq!(option_carte(0xd1f3), "--use-adapter-luid=0,53747");
        assert_eq!(option_carte((1i64 << 32) | 0x8000_0001), "--use-adapter-luid=1,2147483649");
        assert_eq!(option_carte(-1i64 << 32 | 5), "--use-adapter-luid=-1,5");
    }

    /// (v444) « La touche Maj me bloque pour mettre pause sur une vidéo YouTube, ou le défilement
    /// dans la playlist » : la souris des pages ne tient jamais aucune touche (`modifiers` 0), le
    /// bouton gauche tenu se voit dans les déplacements (glisser), les clics rapprochés se
    /// comptent (double clic), et une encoche de molette vers le haut fait remonter la page de
    /// 100 pixels (vers le bas : descendre).
    #[test]
    fn la_souris_des_pages_ne_tient_aucune_touche() {
        let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        let mut s = Souris::default();
        let t0 = Instant::now();
        let m = json(&s.bouge(10, 20));
        assert_eq!((m["type"].as_str(), m["x"].as_i64(), m["y"].as_i64()), (Some("mouseMoved"), Some(10), Some(20)));
        assert_eq!((m["buttons"].as_i64(), m["button"].as_str()), (Some(0), Some("none")));
        let a = json(&s.appuie(10, 20, t0));
        assert_eq!((a["type"].as_str(), a["button"].as_str(), a["clickCount"].as_i64()), (Some("mousePressed"), Some("left"), Some(1)));
        let g = json(&s.bouge(30, 20));
        assert_eq!((g["buttons"].as_i64(), g["button"].as_str()), (Some(1), Some("left")), "un glisser");
        let r = json(&s.relache(30, 20));
        assert_eq!((r["type"].as_str(), r["buttons"].as_i64(), r["clickCount"].as_i64()), (Some("mouseReleased"), Some(0), Some(1)));
        // Un second appui tout près du premier (comme Windows : du point de l'appui), peu après :
        // un double clic ; loin ou tard : un simple.
        assert_eq!(json(&s.appuie(12, 21, t0 + Duration::from_millis(300)))["clickCount"].as_i64(), Some(2));
        assert_eq!(json(&s.relache(12, 21))["clickCount"].as_i64(), Some(2));
        assert_eq!(json(&s.appuie(12, 21, t0 + Duration::from_millis(1500)))["clickCount"].as_i64(), Some(1));
        assert_eq!(json(&s.appuie(40, 21, t0 + Duration::from_millis(1700)))["clickCount"].as_i64(), Some(1));
        let _ = s.relache(40, 21);
        let haut = json(&s.molette(5, 6, 120));
        assert_eq!((haut["type"].as_str(), haut["deltaY"].as_f64(), haut["deltaX"].as_f64()), (Some("mouseWheel"), Some(-100.0), Some(0.0)));
        assert_eq!(json(&s.molette(5, 6, -240))["deltaY"].as_f64(), Some(200.0));
        for e in [s.bouge(1, 1), s.appuie(1, 1, t0), s.relache(1, 1), s.molette(1, 1, 120)] {
            assert_eq!(json(&e)["modifiers"].as_i64(), Some(0), "jamais Maj, Ctrl ni Alt : {e}");
        }
    }
}
