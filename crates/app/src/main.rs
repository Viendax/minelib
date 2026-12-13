//! Minelib — moteur de jeu voxel / FPS.
//!
//! Écrans : accueil → Solo (liste des mondes, nouveau monde) → jeu ; packs de textures ;
//! menu Échap (reprendre, packs de textures, sauvegarder et quitter).
//!
//! Données du joueur : `%APPDATA%\.minelib` sous Windows, `~/.minelib` sous Linux,
//! avec `resourcepacks/` (packs de textures, dossiers ou .zip) et `saves/` (mondes).
//!
//! Commandes en jeu (touches physiques, valables en AZERTY comme en QWERTY) :
//!   clic           capturer la souris          Échap        menu pause
//!   Z Q S D        se déplacer (W A S D en QWERTY)
//!   Espace         sauter / monter en vol      Maj gauche   descendre en vol
//!   Ctrl gauche    courir                       F            voler / marcher
//!   clic gauche    casser                       clic droit   poser
//!   1 à 0, molette choisir dans la barre        clic molette copier le bloc visé
//!   E              inventaire (10 × 3)          N            jour / nuit
//!   C (maintenu)   zoom                         V            VSync on/off
//!   Page ↑ / ↓     distance de rendu
//!   F3             écran de debug
//!   L              éditeur de lumières (F : caméra libre ; Suppr : effacer la lumière)
//!
//! Variables d'environnement :
//!   MINELIB_HOME=<dossier>      remplace le dossier .minelib
//!   MINELIB_WORLD=<nom>         ouvre (ou crée) directement ce monde
//!   MINELIB_SEED=<n>            graine d'un monde créé par MINELIB_WORLD
//!   MINELIB_VIEW=<chunks>       distance de rendu (défaut 10)
//!   MINELIB_VSYNC=1             démarrer avec la VSync (défaut : FPS illimités)
//!   MINELIB_FPS_MAX=<n>         plafond de FPS optionnel
//!   MINELIB_DEBUG=1             F3 ouvert au démarrage
//!   MINELIB_NIGHT=1             commencer de nuit
//!   MINELIB_HEURE=<h>           commencer à cette heure (0 … 24), arrêtée (essais du ciel)
//!   MINELIB_LUNE=<jours>        âge de la lune au départ (0 pleine … 4 nouvelle … 8)
//!   MINELIB_METEO=clear|rain|storm  météo imposée et figée dès l'arrivée (essais)
//!   MINELIB_ZEUS=1|2            la Foudre de Zeus en main à l'arrivée (essais ; 2 : sur soi,
//!                               dans la case d'à côté, pas en main) ;
//!                               MINELIB_ZEUS_CHARGES=<n> : avec tant de charges (0 à 10)
//!   MINELIB_THOR=<s>            la foudre tombe là où l'on regarde toutes les <s> s (essais)
//!   MINELIB_F5=1|2              commencer vu de derrière (1) ou de face (2) (essais)
//!   MINELIB_FOUDRE_FIGEE=1      chaque éclair s'arrête à son plus vif (captures d'essai) ;
//!                               un autre nombre : à tant de secondes après le premier arc
//!   MINELIB_FUSION=0            ne fusionne pas les faces de blocs voisines (essais : pour
//!                               comparer l'image et le nombre de triangles)
//!   MINELIB_EN_LIGNE=1          ouvre MINELIB_WORLD en ligne (construction), dès que le
//!                               compte est connecté (voir MINELIB_TEST_ACCOUNT) (essais)
//!   MINELIB_REJOINDRE=<texte>   rejoint le premier serveur de construction dont le nom
//!                               contient ce texte, dès que le compte est connecté (essais)
//!   MINELIB_CMD=<s>:<commande>[|<s>:<commande>…]  tape ces commandes du tchat, chacune
//!                               <s> secondes après l'entrée dans le monde (essais)
//!   MINELIB_DEMO=1              nouveau monde : mur + toutes les torches colorées
//!   MINELIB_START=<x>,<y>,<z>[,lacet°,tangage°]  position de départ (vol activé ; aussi
//!                               dans un monde neuf et dans la démo)
//!   MINELIB_FPS_START=<x>,<y>,<z>,lacet°  partie FPS : départ du joueur local fixé (essais)
//!   MINELIB_EXIT_AFTER=<s>      quitter automatiquement (tests)
//!   MINELIB_TOURNE=<amplitude°>,<période s>  la vue oscille de gauche à droite (essais des
//!                               rayons quand la caméra tourne vite)
//!   MINELIB_TAILLE=<l>x<h>      taille de la fenêtre au lancement (essais ; 1280x720 sinon)
//!   MINELIB_BORDS=<g>,<h>,<d>,<b> (v490) bords sûrs d'un téléphone donnés à un PC, en pixels
//!                               (gauche, haut, droite, bas : encoche, coins, trait d'accueil ;
//!                               un iPhone 13 couché : 141,0,141,63) (essais des interfaces)
//!   MINELIB_TACTILE=1           (v490) les commandes tactiles dessinées sans écran tactile
//!                               (v491 : `plus`, avec le menu « … » ouvert)
//!                               (essais : captures des joysticks et des boutons)
//!   MINELIB_TELE=<taille 0 à 3>[,plein]  (v492) un écran vidéo posé sur le bloc qu'on regarde
//!                               en arrivant ; « ,plein » : mis en plein écran (essais)
//!   MINELIB_MANETTE=<xbox|ps|switch>[,<quoi>[@<s>[-<fin>]]…]  (v499) une manette de cette famille
//!                               « branchée » sans manette ; chaque <quoi> tenu à partir de <s>
//!                               secondes : un bouton (a, b, x, y, lb, rb, lt, rt, l3, r3, menu,
//!                               vue, haut, bas, gauche, droite), `avance`, `regarde` (essais)
//!   MINELIB_ECRAN=commandes[,clavier|manette|tactile][,fps][@<s>]  (v499) les réglages des
//!                               commandes ouverts au lancement, sur cette page (essais) ;
//!                               (v510) ou titre, solo, nouveau, packs, parametres,
//!                               graphiques, lumieres, son, avances, multi, hote, cartes, fps
//!                               (v513) ou demarrage[,<barre>] : le démarrage du téléphone,
//!                               gardé, sa barre arrêtée là
//!                               (v517) ou inventaire@<s> : l'inventaire ouvert dans le monde,
//!                               achat@<s> : le menu d'achat du FPS
//!                               (v518) ou editeur@<s> : l'éditeur de lumières (au doigt avec
//!                               MINELIB_TACTILE)
//!   MINELIB_TELEPHONE=1         (v510) les menus du téléphone sur un PC : la toile qui défile
//!                               (avec MINELIB_DENSITE et MINELIB_BORDS) (essais)
//!   MINELIB_DEFILE=<0 à 1>      (v510) un menu qui s'ouvre sur la toile y est déjà défilé
//!                               d'autant (0 : en haut, 1 : en bas) (essais)
//!   MINELIB_DENSITE=<px par dp> (v490) finesse d'écran d'un téléphone donnée à un PC (2.625 :
//!                               un téléphone de 1 080 pixels de haut) (essais : la taille des
//!                               boutons tactiles)
//!   MINELIB_PAS_FIXE=<n>        chaque image fait avancer le jeu de 1/<n> s, quel que soit le
//!                               temps qu'elle a pris (essais : les déplacements d'une image à
//!                               l'autre d'une machine à <n> FPS, sous un rendu lent)
//!   MINELIB_SHOT_AT=<s>         capture d'écran automatique à <s> secondes (tests)
//!   MINELIB_CAPTURES=<s>,<n>    une capture à chaque image, n de suite à partir de <s> s (tests)
//!   MINELIB_UI=lobby            écran FPS avec un lobby d'exemple (essais de l'interface) ;
//!                               (v340) MINELIB_EQUIPE=<n> format choisi, MINELIB_EQUIPE_LISTE=1
//!                               sa liste ouverte, MINELIB_AJOUT=1 « Ajouter une carte » ouvert
//!   MINELIB_UI=lumieres         éditeur de lumières ouvert en entrant dans le monde (essais)
//!   MINELIB_UI=settings|graphics paramètres, ou paramètres graphiques, au lancement (essais)
//!   MINELIB_UI=reglages_lumieres paramètres graphiques → lumières, au lancement (essais)
//!   MINELIB_UI=avances|contenu|contenu_code|age  (v370) paramètres avancés (verrouillés s'il
//!                               y a un code), la page du contenu du jeu, son formulaire du
//!                               code, la confirmation des 18 ans, au lancement (essais)
//!   MINELIB_LUMIERES_LENTES=<s> shaders des lumières prêts <s> secondes plus tard (essais)
//!   MINELIB_SMOKE=<x>,<y>,<z>   mode FPS : fumigène posée là toutes les 18 s (essais)
//!   MINELIB_SMOKE_Q=<n>,<pas>   qualité des fumigènes : pas max et longueur (essais)
//!   MINELIB_FEU=<distance>      mode FPS : feu de molotov devant soi toutes les 9 s (essais)
//!   MINELIB_EXPLOSION=<distance> mode FPS : (v372) grenade qui explose devant soi toutes les 6 s
//!                               (MINELIB_EXPLOSION_AGE=<s> : une seule, figée à cet âge)

// (v477) Ce fichier est la racine de la bibliothèque du jeu, lancée par `programme.rs` (qui
// tient l'attribut « pas de fenêtre de console » de Windows) et chargée telle quelle sur Android.

mod account;
mod anticheat;
mod audio;
mod bot_skin;
mod bots;
mod bucket;
mod casque;
mod buildnet;
mod chat;
mod cmdhelp;
mod corpse;
mod crowd;
mod crowdlink;
mod cs;
mod daytime;
mod debug;
mod deathcam;
mod drops;
mod dxc;
mod edge;
mod equip;
mod filtres;
mod navigateur;
mod flashlight;
mod evide;
mod flesh;
mod fluids;
mod grass;
mod fps;
mod fpsmap;
mod frames;
mod friends;
mod garant;
mod garant_worker;
mod gpu_plan;
mod gpu_report;
mod hand;
mod heads;
mod i18n;
mod inventory;
mod jobs;
mod keycomp;
mod keylag;
mod keytest;
mod keys;
mod laps;
mod light_editor;
mod lightnet;
mod lightning;
mod lights;
mod machines;
mod mic;
mod pa;
mod mcimport;
mod menu;
mod manette;
// (v520) Le clavier à l'écran de la manette, sur PC.
mod clavier_manette;
// (v505) Les familles du FPS en ligne : manette avec manette, clavier-souris avec
// clavier-souris.
mod familles;
mod tactile;
mod tele;
// (v510) Les menus du téléphone : plus grands, sur une toile qui défile au doigt.
mod toile;
// (v477) Téléphones : le lancement Android (`android_main`) et le presse-papier de secours.
mod mobile;
// (v525) Les clés de signature des relais vus par ce jeu, données au relais de ce programme.
mod cles_relais;
mod multiplayer;
mod netgame;
mod nvidia;
mod online_copies;
mod parental;
mod passkeys;
mod player;
mod player_model;
mod province_host;
mod radar;
mod save;
// (v498) La scie, ses formes et ses débris.
mod saw;
mod screen;
mod session;
mod skin;
mod solo_maps;
mod spotting;
mod stick;
mod storm;
mod streaming;
mod traces;
mod underwater;
mod update;
mod voice;
mod voie;
mod wand;
mod watch;
mod weapons;
mod weather;
mod worldedit;
mod zeus;

// (v477) Téléphone : pas de crate `arboard` ; `mobile::arboard` en tient lieu sous le même nom.
#[cfg(any(target_os = "android", target_os = "ios"))]
use mobile::arboard;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use menu::{Ctx, GOLD, GREY, RED, WHITE};
use minelib_assets::{list_packs, Options, PackInfo, Paths, ResourcePack};
use minelib_platform::sysmon::SysMonitor;
use minelib_platform::{GameLoop, Input, KeyCode, PlatformWindow};
use minelib_render::{FrameStats, Renderer, Ui};
use save::WorldSummary;
use session::{Session, SessionConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Title,
    Solo,
    NewWorld,
    Packs,
    Settings,
    Graphics,
    /// (v215) Paramètres graphiques → Lumières : réglages de toutes les lumières.
    Lights,
    Controls,
    /// Paramètres → Son : sortie et micro, volumes.
    Sound,
    /// (v307) Paramètres → Paramètres avancés : journal réseau (partage, réception).
    Advanced,
    /// (v311) `/deleteworld` : le créateur confirme la suppression de son monde.
    DeleteWorld,
    /// (v326) Un nouveau monde en ligne, à la limite : confirmer la suppression du plus ancien
    /// monde endormi.
    WorldLimit,
    /// Conversion d'un monde Minecraft en cours (une image affichée avant de bloquer).
    Loading,
    Playing,
    Paused,
    /// Multijoueur : choix du mode, puis liste des parties de ce mode.
    Multiplayer,
    Servers(multiplayer::Kind),
    /// FPS : classement et choix de la carte.
    FpsHome,
    /// Compte : accueil, connexion, inscription, profil, double authentification.
    Account(account::Page),
    /// Choix du monde à ouvrir en construction en ligne.
    HostPick,
    /// (v232) Solo → Cartes FPS : jouer contre des bots sur une carte FPS (de ce PC, ou du
    /// relais, copiée dans ses mondes).
    SoloMaps,
}

/// (v510) Ce que montre la toile des menus d'un téléphone (`toile.rs`) : un écran du jeu, ou ce
/// qui le remplace (la fermeture du jeu, l'âge au premier lancement, un monde qu'on rejoint, un
/// monde qui charge). On revient au même endroit d'un écran qu'on a quitté.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToileEcran {
    Ecran(Screen),
    Fermeture,
    Age,
    Rejoindre,
    Chargement,
}

/// (v510) Ce qu'on a choisi à l'accueil, à cette image (`App::title_actions`).
struct TitleActions {
    solo: bool,
    multi: bool,
    account: bool,
    settings: bool,
    quit: bool,
    do_update: bool,
    share_answer: Option<bool>,
    friends_action: friends::FriendsAction,
}

impl ToileEcran {
    /// Sa largeur minimale et sa hauteur, en points de menu : la toile fait au moins cette
    /// hauteur (plus haute que l'écran, elle défile), et l'échelle descend juste assez pour que
    /// cette largeur tienne. Les menus du jeu tiennent dans 300 points de haut ; ceux qui ont
    /// des listes ou des réglages en nombre en ont plus, pour tout montrer d'un seul défilement
    /// (sans liste qui défile dans la toile qui défile).
    fn mesures(self) -> Option<(f32, f32)> {
        // Rangé pour le téléphone (une colonne) : à sa taille sous le doigt.
        let range = Some((360.0, toile::HAUTEUR));
        // Pas encore : sa mise en page de PC, aussi grande qu'elle tient en largeur.
        let large = Some((533.0, toile::HAUTEUR));
        // Un écran de chargement : la toile est l'écran (son logo, sa barre en bas), à la
        // taille du téléphone.
        let ecran = Some((360.0, 0.0));
        match self {
            ToileEcran::Chargement | ToileEcran::Rejoindre => ecran,
            ToileEcran::Ecran(Screen::Loading) => ecran,
            ToileEcran::Fermeture => ecran,
            ToileEcran::Age => range,
            ToileEcran::Ecran(Screen::DeleteWorld | Screen::WorldLimit) => range,
            // Les réglages des lumières ont leur propre panneau (`light_editor`) : comme avant.
            ToileEcran::Ecran(Screen::Lights) => None,
            ToileEcran::Ecran(
                Screen::Title
                | Screen::Account(_)
                | Screen::Settings
                | Screen::Paused
                | Screen::Solo
                | Screen::NewWorld
                | Screen::Multiplayer
                | Screen::Servers(_)
                | Screen::HostPick
                | Screen::Graphics
                | Screen::Sound
                | Screen::Advanced
                | Screen::Controls
                | Screen::Packs
                | Screen::SoloMaps
                | Screen::FpsHome,
            ) => range,
            _ => large,
        }
    }
}

/// (v215) Sorties son et micros du système, relevés en arrière-plan : le relevé (cpal)
/// prend jusqu'à une seconde sous Windows, l'écran Son s'ouvre tout de suite avec le
/// dernier.
#[derive(Default)]
struct DeviceScan {
    lists: std::sync::Arc<std::sync::Mutex<(Vec<String>, Vec<String>)>>,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl DeviceScan {
    /// Premier relevé lancé dès le démarrage du jeu.
    fn started() -> Self {
        let s = Self::default();
        s.refresh();
        s
    }

    /// Refait le relevé en arrière-plan (sauf s'il est déjà en cours).
    fn refresh(&self) {
        use std::sync::atomic::Ordering;
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let (lists, busy) = (self.lists.clone(), self.busy.clone());
        let spawned = std::thread::Builder::new()
            .name("relevé du son".into())
            .spawn(move || {
                let found = (
                    crate::audio::output_devices(),
                    crate::voice::input_devices(),
                );
                if let Ok(mut l) = lists.lock() {
                    *l = found;
                }
                busy.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.busy.store(false, Ordering::Release);
        }
    }

    /// Le dernier relevé (vide tant que le premier n'est pas fini).
    fn get(&self) -> (Vec<String>, Vec<String>) {
        self.lists.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Seed,
}

/// (v325) Ouverture (ou réveil) d'un monde en ligne envoyée au relais, pas encore confirmée.
struct Hosting {
    /// La copie en ligne où l'on joue ; `fresh` : faite pour cette ouverture (rien à garder
    /// si le relais la refuse).
    dir: PathBuf,
    fresh: bool,
    /// Le monde à envoyer au relais une fois ouvert (signature, nom, paquet) : rien ne part
    /// pour une ouverture refusée.
    upload: ([u8; 32], String, Vec<u8>),
    /// (v326) Le monde endormi supprimé pour faire place à celui-ci (sa copie sur ce PC est
    /// effacée une fois celui-ci ouvert).
    replaced: Option<String>,
    /// (v330) Réveil d'un monde dont la copie n'a pas la clé de terrain (gardée par un invité
    /// devenu propriétaire) : la partie ne s'ouvre qu'une fois le monde réveillé, avec la clé
    /// que donne le relais.
    deferred: bool,
}

/// (v326) Comment ouvrir un monde en ligne.
enum Open {
    /// Un nouveau serveur.
    New,
    /// Un nouveau serveur qui fait place en supprimant le monde endormi `world` (confirmé ;
    /// `code` : double authentification).
    Replacing { world: String, code: Option<u32> },
    /// Le monde endormi `world` réveillé, sous son nom `title`.
    Wake { title: String, world: String },
}

/// (v513) Le démarrage du jeu sur téléphone : « je t'avais dit que l'appli devait avoir le
/// logo du launcher au démarrage avec la barre de chargement » (Viendax, 12 décembre, 23 h 04).
/// De la première image jusqu'à ce que le jeu soit prêt (`loaded` : le compte connecté, 8 s au
/// plus), à la place du menu : le logo, « MINELIB » et la barre (`startup_screen`). Sur PC, la
/// fenêtre reste cachée jusque-là, et le lanceur montre son chargement.
struct Startup {
    /// La barre telle que dessinée, de 0 à 1 : elle va vers ce que le jeu a fait
    /// (`startup_goal`).
    bar: f32,
    /// Depuis combien de temps l'écran est montré, en secondes.
    since: f32,
    /// Essais (`MINELIB_ECRAN=demarrage,<barre>`) : la barre arrêtée là, l'écran gardé.
    fixed: Option<f32>,
}

/// (v515) Les états thermiques de l'appareil, pour le journal (`Game::thermal_tick`).
const THERMAL_NAMES: [&str; 4] = ["normal", "tiède", "chaud", "critique"];

/// (v526) Ce que fait le jeu à chaque état thermique (`THERMAL_NAMES`) : la limite d'images par
/// seconde, et le facteur de l'échelle de rendu (`Renderer::set_heat_scale`). Chaud : l'image du
/// monde plus petite, autant d'images qu'avant ; critique : plus petite encore, et 30 images par
/// seconde au plus (iOS ou Android ralentit alors beaucoup le processeur et la carte).
fn heat_policy(etat: u8) -> (Option<f32>, f32) {
    match etat {
        0 | 1 => (None, 1.0),
        2 => (None, 0.8),
        _ => (Some(30.0), 0.65),
    }
}

/// (v513) Le fond du démarrage (sRGB) : celui des écrans de lancement de l'appli
/// (`ios/Lancement.storyboard`, `android/res/values/demarrage.xml`), la teinte moyenne du fond
/// des menus.
const STARTUP_BACK: [u8; 3] = [34, 36, 42];
/// (v513) Le rail de sa barre (sRGB), le même dans l'écran de lancement de l'iPhone.
const STARTUP_TRACK: [u8; 3] = [14, 15, 18];
/// (v513) Le texte sous le logo, celui du lanceur pendant que le jeu charge.
const STARTUP_TEXT: &str = "Chargement du jeu et connexion au compte…";
/// (v526) Les morceaux de couleur de la barre du démarrage (et de celle de l'écran de lancement
/// de l'iPhone : `GameLoop::splash_colors`).
const STARTUP_SEGMENTS: usize = 40;

/// (v525) L'opacité du fond du message du haut (`draw_message`) : 0,8 jusqu'à la v524, et le
/// titre du menu dessous se lisait à travers.
const MESSAGE_FOND: f32 = 0.96;

/// (v513) Une couleur sRGB (0 à 255) pour l'interface, qui mélange en linéaire.
fn srgb_ui(c: [u8; 3]) -> [f32; 4] {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [f(c[0]), f(c[1]), f(c[2]), 1.0]
}

/// (v513) Où le démarrage dessine, en pixels, sur un écran de `w` × `h` pixels à `densite`
/// pixels par point (dp), aux bords sûrs `bords` (gauche, haut, droite, bas) : le logo et
/// « MINELIB » ensemble au milieu de l'écran entier, la barre en bas de la zone sûre. Les
/// écrans de lancement de l'iPhone (`ios/Lancement.storyboard`) et d'Android
/// (`android/res/drawable/demarrage.xml`) dessinent les mêmes choses aux mêmes endroits avant
/// la première image du jeu (leurs images : `ios/demarrage@2x.png` et `@3x`, rendues par le
/// jeu) : on ne voit que la barre se remplir.
#[derive(Debug, Clone, Copy, PartialEq)]
struct StartupLayout {
    /// Pixels de l'écran par pixel du logo (`LOGO_SIZE`), entier : le pixel art reste net.
    k: f32,
    /// Coin haut gauche du logo.
    logo: (f32, f32),
    /// Pixels de l'écran par pixel de la police pour « MINELIB », et le haut de ses lettres.
    name_scale: f32,
    name_y: f32,
    /// Le rail de la barre (x, y, largeur, hauteur) ; la barre est dedans, à `edge` du bord.
    track: [f32; 4],
    edge: f32,
    /// Pixels de l'écran par pixel de la police pour le texte au-dessus de la barre.
    text_scale: f32,
}

fn startup_layout(w: f32, h: f32, densite: f32, bords: [f32; 4]) -> StartupLayout {
    let d = densite.max(1.0);
    // Un point par pixel du logo : 128 points, le tiers de la hauteur d'un téléphone couché
    // (iPhone 13 : 384 pixels à 3 pixels par point ; iPhone SE, XR, iPad : 256 pixels à 2).
    let k = d.round().max(1.0);
    let logo = minelib_render::textures::LOGO_SIZE as f32 * k;
    let name_scale = 3.0 * k;
    let gap = (4.0 * d).round();
    // « MINELIB » : des lettres de 8 pixels de police, et leur ombre (un de plus).
    let block_h = logo + gap + 9.0 * name_scale;
    let top = ((h - block_h) / 2.0).floor();
    // Le rail : 60 % de la largeur sûre (420 points au plus), 8 points de haut, son bas à
    // 28 points du bas de la zone sûre ; la barre à un point de son bord.
    let (l, r, b) = (bords[0], bords[2], bords[3]);
    let safe_w = (w - l - r).max(1.0);
    let tw = (safe_w * 0.6).min(420.0 * d).round();
    let th = (8.0 * d).round();
    let ty = (h - b - 28.0 * d).round() - th;
    let tx = (l + (safe_w - tw) / 2.0).round();
    StartupLayout {
        k,
        logo: (((w - logo) / 2.0).floor(), top),
        name_scale,
        name_y: top + logo + gap,
        track: [tx, ty, tw, th],
        edge: d.round(),
        text_scale: d.round(),
    }
}

/// (v513) Où doit en être la barre du démarrage : un tiers dès la première image (le rendu est
/// prêt), puis vers 85 % en attendant la connexion au compte ; au bout quand le jeu est prêt.
fn startup_goal(loaded: bool, since: f32) -> f32 {
    if loaded {
        1.0
    } else {
        0.33 + 0.52 * (1.0 - (-since / 2.5).exp())
    }
}

/// (v524) Au plus tant de secondes depuis le début du jeu à attendre la connexion automatique
/// au compte (relais lent ou absent) avant le menu.
const STARTUP_MAX_S: f32 = 8.0;

/// (v524) Le jeu prêt pour le menu (`Game::loaded`) : `frames_drawn` images dessinées (trois :
/// les textures sont sur la carte) et la connexion automatique au compte finie (`settled`), ou
/// `elapsed` secondes depuis le début du jeu (`STARTUP_MAX_S`).
fn startup_ready(frames_drawn: u32, settled: bool, elapsed: f32) -> bool {
    frames_drawn >= 3 && (settled || elapsed >= STARTUP_MAX_S)
}

impl Startup {
    /// (v524) Une image du démarrage, de `dt` secondes : la barre va vers `startup_goal`, puis
    /// au bout en une demi-seconde quand le jeu est prêt (`loaded`). `true` : elle y est et le
    /// jeu est prêt, le menu vient.
    fn step(&mut self, loaded: bool, dt: f32) -> bool {
        self.since += dt;
        match self.fixed {
            Some(v) => self.bar = v.clamp(0.0, 1.0),
            // Prêt : la barre finit en une demi-seconde au plus.
            None if loaded => self.bar = (self.bar + 2.0 * dt).min(1.0),
            None => {
                let goal = startup_goal(false, self.since);
                self.bar += (goal - self.bar).max(0.0) * (1.0 - (-5.0 * dt).exp());
            }
        }
        self.fixed.is_none() && loaded && self.bar >= 1.0
    }
}

/// (v445) Un monde qu'on rejoint ou qu'on réveille, avant que sa partie n'existe : « quand
/// je lance un monde j'ai un message puis le chargement du monde ; je dois voir
/// instantanément le chargement du monde et les étapes chargées s'il y en a, peu importe
/// comment je rejoins un monde quand je le peux » (Viendax, 5 décembre). L'écran de
/// chargement est montré dès le clic (avant : la liste restait, avec « Réveil de … » en
/// rouge, 2 à 3 s), avec ces étapes ; elles restent affichées pendant le chargement du
/// monde lui-même (`world_loading_screen`). Échap : on n'y va plus (`Game::cancel_joining`).
struct Joining {
    /// Le nom du monde, montré au-dessus du titre (vide : pas connu).
    name: String,
    /// Les étapes, dans l'ordre : (nom, où elle en est). La dernière est en cours tant que
    /// la partie n'existe pas.
    steps: Vec<(&'static str, String)>,
    /// Le clic (`Game::time`), et la partie ouverte (depuis le clic, en s).
    since: f32,
    opened: Option<f32>,
    /// (v478) Le code de double authentification que tape le joueur, quand le relais du PC où
    /// est le monde le demande (`Accounts::join_code_asked`).
    code: String,
    /// (v481) Les étapes telles qu'elles étaient montrées, et depuis quand (`Game::time`) rien
    /// n'y a changé (`watch`).
    seen: String,
    moved: f32,
}

/// (v481) L'écran de chargement d'un monde qu'on rejoint ne reste jamais plus longtemps sans
/// que rien n'y change (s) : « si je rejoins j'attends toujours à l'infini […] ça doit être
/// impossible » (Viendax, 7 décembre). Le code que tape le joueur, le réveil par le dépôt et la
/// recherche du monde ont leur propre délai (`Accounts::join_waits_on_its_own`).
const JOIN_STALL_S: f32 = 60.0;

/// (v445) Où en est une étape de `Joining`.
const STEP_RUNNING: &str = "en cours…";
const STEP_DONE: &str = "fait";

/// (v478) Rejoindre un monde ouvert sur le PC d'un ami : l'étape où le jeu l'y cherche, ce
/// qu'est devenue celle d'avant (le réveil par le dépôt, refusé : il est ouvert là-bas), et
/// l'état de l'étape en cours quand son relais demande le code de double authentification.
const STEP_SEEK: &str = "Recherche du monde sur son relais";
const STEP_OPEN_ELSEWHERE: &str = "ouvert sur un autre PC";
const STEP_CODE_ASKED: &str = "code de double authentification demandé";
const STEP_CODE_SENT: &str = "vérification du code…";
const STEP_CODE_WRONG: &str = "code incorrect, réessaie";

impl Joining {
    fn new(name: &str, step: &'static str, time: f32) -> Self {
        Self {
            name: name.to_string(),
            steps: vec![(step, STEP_RUNNING.to_string())],
            since: time,
            opened: None,
            code: String::new(),
            seen: String::new(),
            moved: time,
        }
    }

    /// (v481) À chaque image de l'écran de chargement : vrai quand rien n'a changé dans ses
    /// étapes depuis `JOIN_STALL_S` (le temps de `paused`, une attente qui a son propre délai,
    /// ne compte pas).
    fn watch(&mut self, time: f32, paused: bool) -> bool {
        let line = self.line(|t| t.to_string());
        if paused || line != self.seen {
            self.seen = line;
            self.moved = time;
        }
        time - self.moved > JOIN_STALL_S
    }

    /// (v478) L'étape en cours n'aboutit pas ici (`state` au lieu de « fait ») : `next` la
    /// remplace.
    fn turn(&mut self, state: &str, next: &'static str) {
        let again = self.steps.iter().any(|(n, _)| *n == next);
        self.step(next, STEP_RUNNING);
        let n = self.steps.len();
        if !again && n >= 2 {
            self.steps[n - 2].1 = state.to_string();
        }
    }

    /// (v478) L'étape en cours en est à `state`.
    fn now(&mut self, state: &str) {
        if let Some(last) = self.steps.last_mut() {
            last.1 = state.to_string();
        }
    }

    /// L'étape `step` en est à `state` ; une nouvelle étape finit celles d'avant.
    fn step(&mut self, step: &'static str, state: impl Into<String>) {
        let state = state.into();
        if let Some(at) = self.steps.iter().position(|(n, _)| *n == step) {
            self.steps[at].1 = state;
            return;
        }
        self.settle();
        self.steps.push((step, state));
    }

    /// La partie est ouverte : toutes les étapes d'avant sont faites.
    fn finish(&mut self, time: f32) {
        self.settle();
        self.opened.get_or_insert(time - self.since);
    }

    /// Les étapes d'avant sont faites ; (v478) sauf celle qui n'a pas abouti ici (`turn`).
    fn settle(&mut self) {
        for (_, st) in &mut self.steps {
            if st != STEP_OPEN_ELSEWHERE {
                *st = STEP_DONE.to_string();
            }
        }
    }

    /// La ligne des étapes, chaque morceau passé par `tr` : « Réveil du monde : fait ·
    /// Téléchargement de la carte : 45 % ».
    fn line(&self, tr: impl Fn(&str) -> String) -> String {
        self.steps
            .iter()
            .map(|(n, st)| tr(&format!("{n} : {st}")))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// (v370) Paramètres avancés : le contenu du jeu et le contrôle parental (voir `parental`).
#[derive(Default)]
struct ParentalUi {
    /// Les verrous de ce PC : relus en ouvrant les paramètres avancés et après la fenêtre de
    /// Windows.
    verrous: parental::Verrous,
    /// Paramètres avancés ouverts pour cette visite (le code, ou l'administrateur).
    ouvert: bool,
    /// La page du contenu du jeu et du contrôle parental est à l'écran.
    page: bool,
    /// Monter à ce palier : la confirmation d'âge est à l'écran.
    age: Option<parental::Palier>,
    /// Le formulaire du code (poser ou remplacer) est ouvert.
    formulaire: bool,
    /// Saisie : le code, le même encore ; le champ actif (0, 1).
    code: String,
    code2: String,
    focus: u8,
    /// Le palier le plus haut du verrou qu'on pose.
    max: parental::Palier,
    /// Mot de la dernière action (texte, en rouge ?).
    mot: Option<(String, bool)>,
    /// Codes faux de suite, et l'heure du jeu (`Game::time`) jusqu'à laquelle attendre.
    rates: u32,
    attente: f32,
    /// La fenêtre de Windows est ouverte : ce qu'on lui a demandé, sa réponse à venir.
    demande: Option<(
        parental::Demande,
        std::sync::mpsc::Receiver<Result<(), String>>,
    )>,
}

/// (v326) Nouveau monde à la limite : ce que le relais demande de confirmer.
struct LimitAsk {
    /// La copie qui attend d'être ouverte, faite pour cette ouverture ou non, et sa carte.
    dir: PathBuf,
    fresh: bool,
    map: String,
    /// Le monde endormi qui ferait place (clé, nom), avec un code de double
    /// authentification (`totp`) ; le code tapé, et s'il vient d'être refusé.
    world: String,
    name: String,
    totp: bool,
    code: String,
    wrong: bool,
    /// Un code est parti avec la dernière confirmation.
    sent_code: bool,
}

struct Game {
    /// Compte du joueur et dialogue avec le relais.
    accounts: account::Accounts,
    /// Écran où aller une fois connecté.
    after_login: Screen,
    /// Parties annoncées par le relais (vide tant que le réseau n'existe pas) et ligne
    /// choisie dans la liste.
    servers: Vec<multiplayer::ServerInfo>,
    server_selected: Option<usize>,
    fps_home: multiplayer::FpsHome,
    fps_home_maps_seen: u64,
    /// (v232) Solo → Cartes FPS : état de l'écran, dernière liste du relais vue, et carte du
    /// relais en cours de téléchargement (signature, nom, à jouer ensuite).
    solo_maps: solo_maps::SoloMaps,
    solo_maps_seen: u64,
    solo_map_pending: Option<([u8; 32], String, bool)>,
    /// Lignes de l'écran (index dans `map_rows`, ce qu'elles montrent), refaites quand la
    /// liste change (pas à chaque image : elles regardent les mondes sur le disque).
    solo_rows: (Vec<usize>, Vec<solo_maps::SoloRow>),
    /// Cartes de ce PC déjà jouées en partie FPS en ligne (hébergées ou rejointes) : on
    /// les renvoie au relais s'il ne les a pas, pour qu'elles restent disponibles à tous.
    /// Les autres mondes du joueur ne sont jamais partagés.
    shared_maps: std::collections::HashSet<[u8; 32]>,
    reshared: std::collections::HashSet<[u8; 32]>,
    maps_rev_seen: u64,
    maps_asked: bool,
    /// Son skin (`.minelib/skin.png`), envoyé au relais à la connexion ; fenêtre « Ouvrir »
    /// en cours ; message de l'écran des paramètres ; rotation de l'aperçu.
    my_skin: Option<std::sync::Arc<skin::Skin>>,
    /// (v364) L'aperçu en 3D du skin des paramètres, tourné à la souris, et l'image où il a
    /// été montré pour la dernière fois (pas montré à l'image d'avant : paramètres rouverts).
    skin_spin: skin::Spin,
    skin_spin_frame: u64,
    /// (v364) Images depuis le lancement, et la durée de la dernière (s).
    frame_no: u64,
    frame_dt: f32,
    skin_sent: bool,
    skin_pick: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    skin_msg: Option<(String, bool)>,
    /// Menu déroulant des langues ouvert.
    /// Résultat de « Télécharger la carte » (menu pause d'un serveur de construction).
    download_note: Option<String>,
    /// Menu Échap d'une partie FPS : liste des coéquipiers à exclure ouverte.
    kick_pick: bool,
    /// Amis connus (pour ne refaire leur classement que si la liste change).
    friend_names: Vec<String>,
    /// Lobby : l'hôte du lobby a trouvé cette partie, on la rejoint (après la carte).
    party_go: Option<u64>,
    map_rows: Vec<multiplayer::MapRow>,
    /// (v340) Multijoueur → FPS → « Ajouter une carte » : ses mondes, et la carte en cours
    /// d'envoi au relais (signature, nom).
    add_rows: Vec<multiplayer::AddRow>,
    map_adding: Option<([u8; 32], String)>,
    /// (v495) Monde Minecraft choisi pour un serveur : converti à l'image suivante (dossier,
    /// nom), une fois « Conversion… » affiché (`host_convert_shown`).
    host_converting: Option<(PathBuf, String)>,
    host_convert_shown: bool,
    /// (v513) Sur téléphone, le démarrage (`startup_screen`) ; `None` : fini, ou PC.
    startup: Option<Startup>,
    /// (v495) Premier lancement : l'âge est demandé (`age_ask_screen`), en chiffres tapés là.
    ask_age: bool,
    age_text: String,
    /// (v340) `/fps certif` envoyé au relais (horloge) : sa réponse, même un refus, est dite
    /// dans le tchat.
    certif_asked: Option<f32>,
    sig_cache: fpsmap::SigCache,
    /// Recherche FPS en cours : carte (signature, nom, dossier s'il est là).
    searching: Option<([u8; 32], String, Option<PathBuf>)>,
    /// Monde de construction rejoint mais pas encore téléchargé : (signature, nom, hôte).
    pending_build: Option<([u8; 32], String, String)>,
    /// (v325) Monde de construction en ligne où l'on est : (relais, clé du monde), dit par le
    /// relais en y entrant (`Event::World`). Propriétaire, sa copie le garde en partant.
    world_key: Option<(String, String)>,
    /// (v325) Ouverture (ou réveil) d'un monde en ligne envoyée, pas encore confirmée.
    hosting: Option<Hosting>,
    /// (v330) Clé de terrain du monde de construction où l'on entre, donnée par le relais
    /// (`Event::WorldTerrain`, avant `Hosted` ou `Joined`) : elle n'est pas dans sa carte.
    world_terrain: Option<u64>,
    /// (v325) Réveil d'un monde par son créateur alors qu'un autre en garde le dernier état :
    /// le deuxième clic (même monde, peu après) le confirme.
    wake_confirm: Option<(String, f32)>,
    /// (v326) Nouveau monde à la limite : la confirmation demandée.
    limit_ask: Option<LimitAsk>,
    /// (v449) Liaison directe ami par ami : la question est à l'écran pour cet ami (à la
    /// place de la confirmation des liens directs de la v329).
    direct_ask: Option<String>,
    /// (v427) Mode local demandé (PC de la maison en direct) : la confirmation est à l'écran.
    lan_confirm: bool,
    /// (v427) Liste des serveurs : dernière demande (relue toute seule, voir
    /// `servers_screen`), dernière liste vue, et ce qui était choisi (le même monde, pas le
    /// même rang, quand la liste change).
    servers_asked: f32,
    servers_rev_seen: u64,
    server_pick: Option<PickKey>,
    /// (v370) Contenu du jeu et contrôle parental (Paramètres avancés).
    parental: ParentalUi,
    fps_status: Option<String>,
    /// Mise à jour automatique (GitHub).
    updater: update::Updater,
    /// À l'image d'avant, on jouait (écran de jeu).
    was_playing: bool,
    /// Recherche dans la liste des serveurs, et dans celle des mondes solo.
    server_search: multiplayer::ListSearch,
    world_search: multiplayer::ListSearch,
    /// (v311) Suppression du monde : le code de double authentification en cours de
    /// frappe, et s'il en faut un (le relais l'a dit).
    delete_code: String,
    delete_code_needed: bool,
    /// (v314) Version dont la sortie a déjà été dite dans le tchat du monde où l'on est.
    update_told: u32,
    /// Garant indépendant (au menu : sert ou vérifie la partie d'autres joueurs).
    garant: Option<garant::Garant>,
    /// Garant pendant qu'on joue sa propre partie FPS (deuxième connexion, son propre fil),
    /// et s'il a déjà été tenté pour cette partie.
    garant_worker: Option<garant_worker::GarantWorker>,
    garant_worker_tried: bool,
    /// (v147) La connexion de garant est prêtée à son pays (pas au relais du monde) ; tombée :
    /// prochain essai.
    garant_pays: bool,
    garant_retry: Option<std::time::Instant>,
    /// (v148) Le pays à qui elle est prêtée (province, taille, époque).
    garant_target: Option<([i32; 2], i32, u64)>,
    /// Disponibilité de garant annoncée au relais.
    garant_announced: Option<bool>,
    /// Un monde a été ouvert depuis le lancement (plus de mise à jour automatique sans
    /// demander : bouton sur l'accueil).
    played: bool,
    renderer: Option<Renderer>,
    paths: Paths,
    options: Options,
    /// Pack lu au démarrage, en attendant que le rendu soit prêt.
    startup_pack: Option<ResourcePack>,
    screen: Screen,
    /// Où revenir en quittant l'écran des packs.
    packs_return: Screen,
    /// Où revenir en quittant les paramètres.
    settings_return: Screen,
    /// (v231) Module d'amis (v233 : panneau de l'accueil et du menu Échap) : son état, un
    /// message (invitation envoyée, erreur) et depuis quand il est affiché.
    friends_ui: friends::FriendsUi,
    friends_note: Option<(String, f32)>,
    /// (v271) Ami qu'on vient de demander d'ajouter (panneau, `/ami`, lobby FPS), et quand :
    /// la réponse du relais (refus : pseudo inconnu ; ou la demande envoyée) est dite dans le
    /// panneau. Avant, un refus n'était dit nulle part hors d'un monde en ligne : rien ne se
    /// passait.
    friend_adding: Option<(String, f32)>,
    /// (v344) Demandes de skins au relais : jetons (`SKIN_ASKS_PER_S`, au plus
    /// `SKIN_ASKS_BURST`) et dernier remplissage.
    skin_asks: (f32, std::time::Instant),
    /// (v347) Skins demandés sans réponse encore (pseudo en minuscules, quand) : au plus
    /// `skin_in_flight` à la fois.
    skin_flight: Vec<(String, std::time::Instant)>,
    /// (v347) Le lien avec le relais du monde passe par un serveur relais d'iroh (regardé une
    /// fois par seconde : `account::world_link_slow`).
    skin_slow: (bool, std::time::Instant),
    /// (v347) Dernier « plus tard » du relais (`proto::SKIN_LATER`) : plus aucune demande de
    /// skin pendant `SKIN_LATER_WAIT`.
    skin_later: Option<std::time::Instant>,
    /// (v347) « Plus tard » reçus depuis la dernière ligne du journal, et quand.
    skin_later_log: (u32, std::time::Instant),
    /// (v271) Pseudo proposé par le relais pour un ami inconnu (celui qui lui ressemble :
    /// « lside » pour « 1side ») : bouton « Ajouter » du panneau, tant que le message y est.
    friends_suggest: Option<String>,
    /// (v231) Partie (salle du relais) où l'on est : un ami qui y est déjà n'a ni « Rejoindre »
    /// ni « Inviter ».
    current_room: Option<u64>,
    /// Curseur de réglage tenu à la souris.
    slider_drag: Option<u32>,
    /// (v251) Paramètres graphiques : lignes défilées, et la barre tenue à la souris.
    graphics_scroll: usize,
    graphics_drag: bool,
    /// Écran Son : sorties et micros du système (lus en l'ouvrant), défilement et barre
    /// tenue de chaque liste.
    sound_devices: (Vec<String>, Vec<String>),
    /// (v215) Relevé des sorties et micros en arrière-plan, et quand il a été demandé.
    sound_scan: DeviceScan,
    sound_scan_at: f32,
    /// (v445) Reprise du casque Bluetooth en cours (`casque`), et ce qu'elle a donné (montré
    /// sous le réglage, Paramètres → Son).
    bt_job: Option<std::sync::mpsc::Receiver<casque::Reclaim>>,
    bt_note: Option<String>,
    /// (v215) Fréquence de l'écran où est la fenêtre (Hz), relue toutes les 3 s.
    refresh_hz: Option<f32>,
    /// (v215) Paramètres graphiques → Lumières hors d'une partie : les réglages relus de
    /// `.minelib/lumieres.txt` (en jeu, ceux de la partie), et leur fenêtre.
    menu_lights: Option<lights::Lights>,
    menu_light_editor: light_editor::Editor,
    sound_scroll: [usize; 2],
    sound_drag: [bool; 2],
    /// Distance de rendu permise par la mémoire vive (mesurée au lancement).
    ram_view_limit: i32,
    /// Plein écran réellement appliqué à la fenêtre.
    applied_fullscreen: Option<bool>,
    /// Écran branché sur la carte qui dessine (pas de recopie Optimus) : le jeu s'y place.
    /// (dernière vérification, nom de l'écran où le jeu a été placé)
    direct_display: (Option<std::time::Instant>, Option<String>),
    /// (v472) Le profil NVIDIA du jeu, écrit tout seul au lancement (`nvidia.rs`).
    nvidia_profile: nvidia::Profile,
    /// Champ texte de la sensibilité (en cours de saisie ou non).
    sens_text: String,
    sens_focus: bool,
    /// Touches du jeu, et action en attente d'une nouvelle touche.
    keys: keys::Bindings,
    /// (v499) La manette dans les menus : son curseur.
    manette: manette::Manette,
    /// (v505) Les familles du FPS en ligne (`familles`), le compte dont elles sont relues
    /// (`comptes/<pseudo>.familles`), et la manche vue à l'image d'avant (partie, manche).
    familles: familles::Familles,
    familles_de: String,
    familles_manche: Option<(u64, u8)>,
    binding: Option<keys::Action>,
    /// (v520) Les réglages de la manette : la ligne touchée attend le bouton qui fera son
    /// travail (en FPS ou en construction, et le travail).
    pad_binding: Option<(bool, minelib_platform::PadButton)>,
    /// (v520) Le clavier à l'écran de la manette (PC : un champ de texte a la main, on joue à
    /// la manette).
    clavier_manette: clavier_manette::ClavierManette,
    /// (v520) La famille de la dernière manette vue (les noms de ses boutons, dans l'aide du
    /// clavier à l'écran).
    pad_kind_vu: minelib_platform::PadKind,
    /// Menu des touches : onglet FPS (sinon Build) et lignes défilées.
    keys_tab_fps: bool,
    /// (v499) Réglages des commandes : l'appareil dont on montre les réglages.
    keys_device: manette::Onglet,
    keys_scroll: usize,
    /// Barre de défilement du menu des touches tenue à la souris.
    keys_drag: bool,
    session: Option<Session>,
    config: SessionConfig,
    ui: Ui,
    sysmon: SysMonitor,
    time: f32,
    frame_times: VecDeque<f32>,
    last_stats: FrameStats,
    exit_after: Option<f32>,
    /// Images dessinées depuis le lancement (la fenêtre apparaît après les premières).
    frames_drawn: u32,
    /// Lancement du jeu.
    started: std::time::Instant,
    /// (v409) Moments du démarrage (secondes depuis `boot_s`) : rendu prêt, connexion
    /// automatique au compte finie. Au journal et au lanceur quand la fenêtre apparaît.
    boot: BootTimes,
    /// Capture automatique à ce temps (essais).
    shot_at: Option<f32>,
    /// (v251) Dernière capture (en mémoire, le PNG s'écrit en tâche de fond) et le moment où
    /// elle a été prise : Ctrl+C la copie (en jeu, peu après : `SHOT_COPY_S`).
    last_shot: Option<LastShot>,
    show_debug: bool,
    fps_max: Option<f32>,
    /// (v515) L'état thermique de l'appareil et la minuterie de sa lecture (`thermal_tick`).
    thermal: (u8, f32),
    /// (v515) La limite d'images par seconde d'un téléphone qui chauffe. (v526) Seulement à
    /// l'état critique.
    thermal_cap: Option<f32>,
    /// (v526) Le facteur de l'échelle de rendu d'un téléphone qui chauffe
    /// (`Renderer::set_heat_scale`, 1 sinon).
    heat_scale: f32,
    frame_start: Instant,
    // Écran Solo
    worlds: Vec<WorldSummary>,
    selected_world: Option<usize>,
    /// (v363) Le monde solo dont on demande de confirmer la suppression (rang dans `worlds`).
    solo_delete: Option<usize>,
    world_scroll: usize,
    last_row_click: (Option<usize>, f32),
    // Nouveau monde
    new_name: String,
    new_seed: String,
    focus: Field,
    // Packs
    packs: Vec<PackInfo>,
    /// Pack actif, et pack demandé (appliqué en fin d'image, quand le rendu est libre).
    current_pack: String,
    pack_request: Option<PackInfo>,
    /// (v501) D'où vient le pack du rendu : `None` pour celui du jeu, lu dans l'exécutable,
    /// sinon le nom d'un pack du dossier (`pack_upkeep`).
    pack_loaded: Option<String>,
    /// (v501) Le pack voulu (`wanted_pack`) qui n'a pas pu se lire : pas réessayé à chaque image.
    pack_refused: Option<Option<String>>,
    message: Option<(String, f32)>,
    /// Écran branché sur une autre carte que celle qui dessine (Optimus) : son nom.
    optimus: Option<String>,
    /// (v228) Partie graphique intégrée voulue au lancement (`Options::igpu`) : le choix
    /// changé depuis ne compte qu'au prochain lancement.
    igpu_at_start: bool,
    /// (v495) « PC de la maison » au lancement (`Options::local_network`) : changé depuis, il ne
    /// compte qu'au prochain lancement (le bouton ↻ le relance).
    lan_at_start: bool,
    /// (v495) Le joueur a demandé de redémarrer le jeu (`request_restart`) : la fermeture qui
    /// commence relancera le jeu (`Closing::relaunch`).
    relaunch_asked: bool,
    /// Shaders des lumières à lancer dès que possible (lumières utilisées ces derniers
    /// jours).
    warm_lights: bool,
    /// Mémoire vidéo utilisée et budget Windows, relus chaque seconde.
    vram: Option<(minelib_platform::VramMonitor, std::time::Instant, bool)>,
    auto_world: Option<String>,
    /// (v499) Essais : l'écran à ouvrir au lancement (`MINELIB_ECRAN`).
    auto_screen: Option<String>,
    /// (v510) Les menus du téléphone (`toile.rs`) : le défilement de la toile au doigt, l'écran
    /// qu'elle montre, et où l'on en était dans les écrans quittés (on y revient au même
    /// endroit).
    toile: toile::Defilement,
    toile_ecran: Option<ToileEcran>,
    toile_gardes: Vec<(ToileEcran, f32)>,
    /// (v510) La hauteur de ce que le menu de la toile a dessiné à l'image d'avant (points de
    /// menu), s'il l'a dit (`menu::Ctx::contenu`).
    toile_contenu: Option<f32>,
    /// Essais (`MINELIB_EN_LIGNE=1`) : monde à ouvrir en ligne dès que le compte est connecté.
    auto_online: Option<PathBuf>,
    /// (v318) Essais (`MINELIB_REJOINDRE`) : serveur de construction à rejoindre (un morceau
    /// de son nom), et quand sa liste a été demandée.
    auto_join: Option<String>,
    auto_join_asked: f32,
    pending_open: Option<(PathBuf, u32)>,
    /// (v445) Le monde qu'on rejoint, avant que sa partie n'existe (`Joining`) ; et un
    /// monde qu'on a renoncé à rejoindre (Échap) : s'il s'ouvre quand même, on en repart.
    joining: Option<Joining>,
    join_cancelled: bool,
    /// (v309) La partie doit repartir d'une origine plus proche du joueur (`Session::
    /// wants_rebase`) : faite en fin d'image (`rebase_world`).
    rebase: bool,
    /// (v322) L'origine imposée à la prochaine ouverture (`SessionConfig::origin`) : celle
    /// d'une partie FPS (`Session::take_rebase_origin`).
    next_origin: Option<minelib_world::ChunkPos>,
    /// Vider tous les maillages GPU (changement de monde) en fin d'image.
    clear_meshes: bool,
    quit: bool,
    /// (v459) Le jeu se ferme, ou redémarre pour une mise à jour : les mondes du relais de ce
    /// PC partent d'abord au dépôt (`request_quit`).
    closing: Option<Closing>,
}

/// (v501) Le pack de textures à prendre : `None` pour celui du jeu, lu dans l'exécutable — en
/// mode FPS (`fps`), quoi qu'il y ait dans le dossier des packs, même un pack du même nom ; sinon
/// celui que le joueur a choisi (`chosen`), s'il est encore parmi les packs du dossier (`packs`),
/// sinon celui du jeu (comme au lancement).
fn pack_wanted(fps: bool, chosen: &str, packs: &[PackInfo]) -> Option<String> {
    (!fps && packs.iter().any(|p| p.name == chosen)).then(|| chosen.to_string())
}

/// (v459) « Ça ne doit pas arriver » (Viendax, 6 décembre, devant un monde que son portable ne
/// rouvrait plus) : le jeu du PC fixe avait été fermé une seconde après que Foxy eut quitté le
/// monde ; son relais n'avait encore ni posé sa nouvelle version au dépôt, ni rendu son bail.
/// Maintenant, le jeu qui se ferme (croix de la fenêtre, « Quitter », redémarrage d'une mise à
/// jour) laisse d'abord son relais les ranger (`minelib_relay::Handle::put_away_worlds`), en
/// montrant un écran « Fermeture du jeu… ».
///
/// (v460) « Même s'il clique sur la croix qui ferme tout de suite, que ça ne dérange jamais
/// les sauvegardes » (Viendax, 6 décembre, 21 h 47). La croix, de nouveau, ferme la fenêtre
/// tout de suite, mais plus le jeu : il finit de ranger ses mondes sans elle, son caché,
/// puis s'arrête. De même au bout de `CLOSING_SHOWN` sans avoir fini. Il ne s'arrête sans
/// avoir fini qu'au bout de `CLOSING_MAX`. Un jeu lancé pendant ce temps l'attend
/// (`update::hold_instance_lock_waiting`).
struct Closing {
    since: Instant,
    /// Une mise à jour attend de redémarrer le jeu (sinon, il se ferme).
    update: bool,
    /// (v495) Le joueur a demandé de redémarrer le jeu (le bouton ↻ d'une option qui ne compte
    /// qu'au prochain lancement) : relancé une fois les mondes rangés (`update::relaunch`).
    relaunch: bool,
    /// Mondes encore à poser au dépôt (dernier compte).
    left: usize,
    /// Au moins ce temps (des mondes confiés à leur relais de secours : que leurs messages
    /// partent).
    min: Duration,
    /// Fini (rangé, ou `CLOSING_MAX` passé).
    done: bool,
    /// (v460) La croix, de nouveau : la fenêtre se cache à l'image suivante.
    hide_asked: bool,
    /// (v460) Fenêtre cachée : le joueur ne voit plus rien ; le jeu finit sans elle.
    hidden: bool,
    /// (v487) Fenêtre réduite dans la barre des tâches dès qu'il faut attendre.
    minimized: bool,
}

/// (v460) L'écran « Fermeture du jeu… » reste au plus ce temps ; ensuite, la fenêtre se cache
/// et le jeu finit sans elle.
const CLOSING_SHOWN: Duration = Duration::from_secs(20);

/// (v459) La fermeture du jeu attend au plus ce temps que les mondes partent au dépôt : 20 s,
/// fenêtre ouverte. (v460) Une minute, dont tout ce qui dépasse `CLOSING_SHOWN` fenêtre
/// cachée (un jeu lancé pendant ce temps attend un peu plus : 70 s).
const CLOSING_MAX: Duration = Duration::from_secs(60);

/// (v427) Liste des serveurs à l'écran : relue toutes les 5 s (voir `servers_screen`).
const SERVERS_EVERY: f32 = 5.0;

/// (v427) Ce qui désigne une ligne de la liste des serveurs d'une liste à l'autre : son relais
/// (zéro : celui où l'on est), son numéro de partie, son monde et son nom.
type PickKey = ([u8; 32], u64, String, String);

fn pick_key(e: &minelib_net::proto::ServerEntry) -> PickKey {
    (e.relay_key, e.id, e.world.clone(), e.name.clone())
}

/// (v409) Début du processus du jeu (tout en haut de `main`).
static PROCESS_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Secondes depuis le début du processus du jeu.
fn boot_s() -> f32 {
    PROCESS_START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f32()
}

/// (v409) Moments du démarrage du jeu, depuis le début de son processus.
#[derive(Default)]
struct BootTimes {
    /// Rendu prêt (carte graphique, shaders des menus).
    renderer: Option<f32>,
    /// Connexion automatique au compte finie (connecté, code demandé, refusée, ou pas de
    /// compte gardé).
    account: Option<f32>,
    /// (v420) Tous les shaders lancés au démarrage prêts (`Renderer::startup_shaders_ready`).
    shaders: Option<f32>,
}

/// Ce que le jeu écrit pour le lanceur quand sa fenêtre apparaît (`MINELIB_READY_FILE`) :
/// « ok », puis ses durées (le lanceur ne regarde que si le fichier existe, et recopie les
/// lignes dans `bin\lanceur.txt`).
fn ready_text(boot: &BootTimes, shown: f32, frames: u32, logged_in: bool) -> String {
    let s = |t: f32| format!("{t:.2}").replace('.', ",");
    let mut text = String::from("ok\n");
    match boot.renderer {
        Some(t) => text += &format!("rendu prêt à {} s\n", s(t)),
        None => text += "rendu pas prêt\n",
    }
    match boot.account {
        Some(t) => {
            text += &format!(
                "connexion au compte finie à {} s ({})\n",
                s(t),
                if logged_in { "compte connecté" } else { "pas connecté" }
            )
        }
        None => text += "connexion au compte pas finie : fenêtre montrée sans l'attendre\n",
    }
    text += &format!("fenêtre montrée à {} s ({frames} images)\n", s(shown));
    text
}

impl Game {
    fn new() -> anyhow::Result<Self> {
        let paths = minelib_assets::init()?;
        // (v325) Copies en ligne sans monde, ou à moitié faites.
        online_copies::tidy(&paths.root);
        let keys = keys::Bindings::load(&paths.root.join("keys.txt"));
        // (v495) Premier lancement (pas encore de fichier d'options) : l'âge du joueur est
        // demandé avant tout (`age_ask_screen`). Pas pour un lancement d'essai qui ouvre un
        // monde tout seul ; `MINELIB_AGE=1` la montre quand même.
        let ask_age = (!paths.options.exists() && std::env::var("MINELIB_WORLD").is_err())
            || std::env::var("MINELIB_AGE").is_ok();
        let mut options = Options::load(&paths.options);
        // (v379) Le palier par défaut passe à 12 ans : l'ancien défaut (tout public) aussi, une
        // fois (`parental::migrer_v379`).
        if parental::migrer_v379(&mut options.palier, &minelib_assets::data_dir()) {
            if let Err(e) = options.save(&paths.options) {
                log::error!("options : {e:#}");
            }
            log::info!("contenu du jeu : 12 ans et plus, le nouveau défaut (avant : tout public)");
        }
        // (v370) Le contenu du jeu : le palier choisi, borné par le contrôle parental de ce PC.
        let verrous = parental::lire();
        let palier = parental::appliquer(
            parental::Palier::from_nom(&options.palier).unwrap_or_default(),
            &verrous,
        );
        log::info!(
            "contenu du jeu : {}{}{}",
            palier.libelle(),
            if verrous.actif() { " (contrôle parental de ce PC)" } else { "" },
            // (v382) Un compte Windows standard : 18 ans demande un administrateur.
            if verrous.standard { " ; compte Windows standard" } else { "" }
        );
        // (v449) L'option « Liens directs » (`hote_direct`) ne fait plus rien : le nœud du jeu
        // est toujours anonyme, la liaison directe se règle ami par ami.
        // (v427) Entre les PC de la maison : par le réseau (par défaut) ou en local.
        minelib_net::lan::set_enabled(options.local_network);
        // (v329) Les nœuds du jeu prennent une adresse chez un serveur TURN
        // (`relais_turn.txt`) : un chemin de plus pour les tunnels, sans passeur.
        minelib_p2p::enable_turn();
        account::set_invitation(&options.invitation);
        // (v307) Journal réseau : partagé si le joueur l'a accepté ; reçu si ce PC, quand
        // il est le relais, l'a demandé (paramètres avancés).
        minelib_net::netlog::set_share(options.share_netlog == Some(true));
        minelib_relay::set_receive_logs(options.receive_netlogs);
        // (Dépôt) Le relais tenu par ce PC pose-t-il dehors (`depot_dehors=`).
        minelib_relay::set_depot_outside(options.depot_outside);
        // (v349) Place des mondes du relais tenu par ce PC (`place_mondes_mo=`).
        minelib_relay::set_world_space(options.world_space_mb as u64 * 1_000_000);
        // (v352) Cartes partagées avec les autres joueurs (`partage_cartes_mo=`, `_ko=`).
        minelib_p2p::cartes::set_game_limits(
            u64::from(options.map_share_mb),
            u64::from(options.map_share_kbps),
        );
        // (v308) Passeur : seulement si le joueur l'a accepté.
        minelib_net::fast::set_passeur_allowed(options.passeur == Some(true));
        jobs::set_uniform_sharing(options.cpu_uniform);
        crate::audio::set_output(&options.audio_out);
        crate::voice::set_input(&options.audio_in);
        crate::voice::set_mic_gain(options.volume_mic);
        crate::audio::set_master(options.volume);
        crate::audio::set_mute_background(options.mute_background);
        crate::audio::set_weather_volume(options.volume_weather);
        let packs = list_packs(&paths.resourcepacks);
        let pack = packs
            .iter()
            .find(|p| p.name == options.resource_pack)
            .and_then(|p| {
                ResourcePack::open(p)
                    .map_err(|e| log::error!("pack « {} » : {e:#}", p.name))
                    .ok()
            });
        // (v501) Un pack du dossier, ou celui du jeu (`pack_loaded`).
        let pack_loaded = pack.as_ref().map(|p| p.name.clone());
        let pack = pack.map_or_else(ResourcePack::builtin, Ok)?;
        let view_distance = env_parse("MINELIB_VIEW")
            .unwrap_or(options.render_distance)
            .clamp(2, session::MAX_VIEW_DISTANCE);
        let mut accounts = account::Accounts::new(
            options.relay.clone(),
            &options.relay_key,
            paths.root.join("relay"),
            options.pseudo.clone(),
        );
        // (v231) Invisible pour ses amis : redit au relais à chaque connexion.
        accounts.invisible = options.invisible;
        log::info!("démarrage : options, pack et comptes prêts à {:.2} s", boot_s());
        Ok(Self {
            accounts,
            after_login: Screen::Title,
            servers: Vec::new(),
            server_selected: None,
            fps_home: multiplayer::FpsHome::default(),
            friend_names: Vec::new(),
            my_skin: None,
            skin_spin: skin::Spin::default(),
            skin_spin_frame: 0,
            frame_no: 0,
            frame_dt: 0.0,
            skin_sent: false,
            skin_pick: None,
            skin_msg: None,
            download_note: None,
            kick_pick: false,
            party_go: None,
            fps_home_maps_seen: u64::MAX,
            solo_maps: solo_maps::SoloMaps::default(),
            solo_maps_seen: u64::MAX,
            solo_map_pending: None,
            solo_rows: (Vec::new(), Vec::new()),
            shared_maps: Default::default(),
            reshared: Default::default(),
            maps_rev_seen: 0,
            maps_asked: false,
            map_rows: Vec::new(),
            add_rows: Vec::new(),
            map_adding: None,
            host_converting: None,
            host_convert_shown: false,
            startup: minelib_platform::MOBILE.then_some(Startup {
                bar: 0.0,
                since: 0.0,
                fixed: None,
            }),
            ask_age,
            age_text: String::new(),
            certif_asked: None,
            sig_cache: fpsmap::SigCache::default(),
            searching: None,
            pending_build: None,
            world_key: None,
            hosting: None,
            world_terrain: None,
            wake_confirm: None,
            limit_ask: None,
            direct_ask: None,
            lan_confirm: false,
            servers_asked: -100.0,
            servers_rev_seen: 0,
            server_pick: None,
            parental: ParentalUi {
                verrous: verrous.clone(),
                ..Default::default()
            },
            fps_status: None,
            updater: update::Updater::new(),
            was_playing: false,
            server_search: Default::default(),
            world_search: Default::default(),
            delete_code: String::new(),
            delete_code_needed: false,
            update_told: 0,
            garant: None,
            garant_worker: None,
            garant_worker_tried: false,
            garant_pays: false,
            garant_retry: None,
            garant_target: None,
            garant_announced: None,
            played: false,
            renderer: None,
            worlds: save::list_worlds(&paths.saves),
            paths,
            options,
            startup_pack: Some(pack),
            screen: Screen::Account(account::Page::Welcome),
            packs_return: Screen::Title,
            settings_return: Screen::Title,
            friends_ui: friends::FriendsUi::default(),
            friends_note: None,
            friend_adding: None,
            skin_asks: (SKIN_ASKS_BURST, std::time::Instant::now()),
            skin_flight: Vec::new(),
            skin_slow: (false, std::time::Instant::now()),
            skin_later: None,
            skin_later_log: (0, std::time::Instant::now()),
            friends_suggest: None,
            current_room: None,
            slider_drag: None,
            graphics_scroll: 0,
            graphics_drag: false,
            sound_devices: (Vec::new(), Vec::new()),
            sound_scan: DeviceScan::started(),
            sound_scan_at: 0.0,
            bt_job: None,
            bt_note: None,
            refresh_hz: None,
            menu_lights: None,
            menu_light_editor: light_editor::Editor::default(),
            sound_scroll: [0; 2],
            sound_drag: [false; 2],
            ram_view_limit: session::ram_view_limit(),
            applied_fullscreen: None,
            direct_display: (None, None),
            nvidia_profile: nvidia::Profile::default(),
            sens_text: String::new(),
            sens_focus: false,
            keys,
            manette: Default::default(),
            familles: familles::Familles::new(if minelib_platform::MOBILE {
                minelib_net::proto::FAMILLE_TACTILE
            } else {
                minelib_net::proto::FAMILLE_CLAVIER
            }),
            familles_de: String::new(),
            familles_manche: None,
            binding: None,
            pad_binding: None,
            clavier_manette: Default::default(),
            pad_kind_vu: Default::default(),
            keys_tab_fps: false,
            keys_device: Default::default(),
            keys_scroll: 0,
            keys_drag: false,
            session: None,
            config: SessionConfig {
                view_distance,
                far_origin: true,
                origin: None,
                terrain: None,
            },
            ui: Ui::default(),
            sysmon: SysMonitor::start(),
            time: 0.0,
            frame_times: VecDeque::new(),
            last_stats: FrameStats::default(),
            exit_after: env_parse("MINELIB_EXIT_AFTER"),
            shot_at: env_parse("MINELIB_SHOT_AT"),
            last_shot: None,
            frames_drawn: 0,
            started: std::time::Instant::now(),
            boot: BootTimes::default(),
            show_debug: env_parse::<u8>("MINELIB_DEBUG").is_some_and(|v| v != 0),
            fps_max: env_parse::<f32>("MINELIB_FPS_MAX").filter(|&f| f > 0.0),
            thermal: (0, 0.0),
            thermal_cap: None,
            heat_scale: 1.0,
            frame_start: Instant::now(),
            selected_world: None,
            solo_delete: None,
            world_scroll: 0,
            last_row_click: (None, 0.0),
            new_name: String::new(),
            new_seed: String::new(),
            focus: Field::Name,
            packs,
            current_pack: String::new(),
            pack_request: None,
            pack_loaded,
            pack_refused: None,
            message: None,
            auto_world: std::env::var("MINELIB_WORLD")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            toile: toile::Defilement::default(),
            toile_ecran: None,
            toile_gardes: Vec::new(),
            toile_contenu: None,
            auto_screen: std::env::var("MINELIB_ECRAN")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            auto_online: None,
            auto_join: std::env::var("MINELIB_REJOINDRE")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            auto_join_asked: -10.0,
            pending_open: None,
            joining: None,
            join_cancelled: false,
            rebase: false,
            next_origin: None,
            clear_meshes: false,
            quit: false,
            closing: None,
            optimus: None,
            igpu_at_start: false,
            lan_at_start: false,
            relaunch_asked: false,
            warm_lights: false,
            vram: None,
        })
        .map(|mut g| {
            // (v495) « PC de la maison » tel qu'il est pris à ce lancement.
            g.lan_at_start = g.options.local_network;
            minelib_render::set_translator(i18n::translate);
            i18n::set(&g.options.language);
            // Connexion au compte dès le démarrage, pendant que le lanceur est encore affiché
            // et que le jeu se charge (fenêtre cachée) : on arrive dans le jeu déjà connecté.
            g.accounts.poll();
            g.shared_maps = load_shared(&g.paths.root);
            // Partie FPS en ligne laissée en cours : on garde cette version pour la finir.
            g.updater.hold = update::match_lock(&g.paths.root);
            g.my_skin = std::fs::read(g.paths.root.join("skin.png"))
                .ok()
                .and_then(|b| skin::Skin::from_png(&b).ok());
            if std::env::var("MINELIB_UI").is_ok_and(|v| v == "settings") {
                g.screen = Screen::Settings;
            }
            // (v201) Paramètres graphiques ouverts au lancement (essais de l'interface).
            if std::env::var("MINELIB_UI").is_ok_and(|v| v == "graphics") {
                g.screen = Screen::Graphics;
            }
            // (v215) Paramètres graphiques → Lumières au lancement (essais de l'interface).
            if std::env::var("MINELIB_UI").is_ok_and(|v| v == "reglages_lumieres") {
                g.screen = Screen::Lights;
            }
            // (v370) Paramètres avancés, contenu du jeu, contrôle parental (essais).
            match std::env::var("MINELIB_UI").as_deref() {
                Ok("avances") => g.screen = Screen::Advanced,
                Ok("contenu") | Ok("contenu_code") => {
                    g.screen = Screen::Advanced;
                    g.parental.ouvert = true;
                    g.parental.page = true;
                    g.parental.formulaire = std::env::var("MINELIB_UI").is_ok_and(|v| v == "contenu_code");
                }
                Ok("age") => {
                    g.screen = Screen::Advanced;
                    g.parental.ouvert = true;
                    g.parental.age = Some(parental::Palier::DixHuit);
                }
                _ => {}
            }
            // Essais de l'interface : écran FPS avec un lobby d'exemple.
            if std::env::var("MINELIB_UI").is_ok_and(|v| v == "lobby") {
                g.screen = Screen::FpsHome;
                g.accounts.friends = vec![
                    ("Alice".into(), true),
                    ("Bastien_le_tres_long_pseudo".into(), true),
                    ("Chloé".into(), false),
                    ("Dimitri".into(), true),
                    ("Emma".into(), false),
                ];
                g.accounts.party = (7, vec!["Alice".into(), "Moi".into(), "Dimitri".into()]);
                g.accounts.invites = vec!["Zoé".into()];
                g.map_rows = vec![multiplayer::MapRow {
                    sig: [1; 32],
                    name: "Dust de blocs".into(),
                    author: "Alice".into(),
                    local: None,
                    waiting: 3,
                    plays: 12,
                    configured: true,
                    players: 10,
                    stored: true,
                    certified: false,
                }];
                // (v340) Une carte certifiée, et deux d'autres formats (« Équipe »).
                for (k, (name, players, plays, certified)) in [
                    ("Mirage de pierre", 10u8, 4u32, true),
                    ("Petit duel", 2, 7, false),
                    ("Arène 2v2", 4, 30, true),
                ]
                .into_iter()
                .enumerate()
                {
                    g.map_rows.push(multiplayer::MapRow {
                        sig: [k as u8 + 2; 32],
                        name: name.into(),
                        author: "Fox".into(),
                        local: None,
                        waiting: 0,
                        plays,
                        configured: true,
                        players,
                        stored: true,
                        certified,
                    });
                }
                multiplayer::sort_rows(&mut g.map_rows);
                // Lignes d'exemple gardées tant que le relais n'a pas donné sa liste.
                g.fps_home_maps_seen = g.accounts.maps_rev;
                if let Ok(n) = std::env::var("MINELIB_EQUIPE") {
                    g.fps_home.team = n.parse().unwrap_or(5);
                }
                g.fps_home.team_open = std::env::var("MINELIB_EQUIPE_LISTE").is_ok();
                if std::env::var("MINELIB_AJOUT").is_ok() {
                    g.fps_home.adding = true;
                    g.add_rows = vec![
                        multiplayer::AddRow {
                            dir: PathBuf::from("a"),
                            sig: [9; 32],
                            name: "Mon Dust".into(),
                            players: 10,
                            configured: true,
                            listed: false,
                        },
                        multiplayer::AddRow {
                            dir: PathBuf::from("b"),
                            sig: [10; 32],
                            name: "Arène 2v2".into(),
                            players: 4,
                            configured: true,
                            listed: true,
                        },
                        multiplayer::AddRow {
                            dir: PathBuf::from("c"),
                            sig: [11; 32],
                            name: "Nouveau monde 3".into(),
                            players: 10,
                            configured: false,
                            listed: false,
                        },
                    ];
                }
            }
            // (v424) Pour mesurer le lancement : la fenêtre se crée juste après.
            log::info!("démarrage : jeu préparé à {:.2} s", boot_s());
            g
        })
    }

    /// Enregistre une capture dans `.minelib/screenshots` (en tâche de fond) et l'annonce
    /// dans le tchat avec un lien (clic, tchat ouvert : copie dans le presse-papier).
    fn save_screenshot(&mut self, shot: minelib_render::Screenshot) {
        let dir = self.paths.root.join("screenshots");
        let _ = std::fs::create_dir_all(&dir);
        let base = stamp();
        let mut path = dir.join(format!("{base}.png"));
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = dir.join(format!("{base}_{n}.png"));
        }
        let name = file_name(&path);
        log::info!("capture d'écran : {}", path.display());
        let target = path.clone();
        let rgba = std::sync::Arc::new(shot.rgba);
        let pixels = rgba.clone();
        let (width, height) = (shot.width, shot.height);
        std::thread::spawn(move || {
            if let Err(e) = image::save_buffer(
                &target,
                &pixels,
                width,
                height,
                image::ExtendedColorType::Rgba8,
            ) {
                log::error!("capture d'écran {} : {e}", target.display());
            }
        });
        self.last_shot = Some(LastShot {
            path: path.clone(),
            rgba,
            width,
            height,
            at: self.time,
        });
        // (v371) Essais : une suite de captures (`MINELIB_CAPTURES`) n'écrit rien dans le tchat
        // (ses lignes se retrouvaient sur les captures suivantes).
        if std::env::var_os("MINELIB_CAPTURES").is_some() {
            return;
        }
        match &mut self.session {
            Some(s) => s.chat.say_link(
                format!("Capture enregistrée : {name} (Ctrl+C, ou T puis clic : copier)"),
                chat::YELLOW,
                path,
            ),
            None => self.notify(format!("Capture enregistrée : {name} (Ctrl+C : copier)")),
        }
    }

    /// (v251) « Ctrl+C dans le jeu pour copier rapidement mon screen après l'avoir pris, avec
    /// le même message que si on clique » : la dernière capture, prise il y a moins de
    /// `SHOT_COPY_S`, copiée dans le presse-papier (depuis la mémoire : son PNG est peut-être
    /// encore en train de s'écrire). (v262) Dans les menus et le tchat ouvert, à tout moment ;
    /// pas avec du texte sélectionné dans le tchat (Ctrl+C copie ce texte), ni en écrivant
    /// dans la page d'un écran, ni en réglant une touche. « Le C de ce Ctrl+C ne
    /// déclenche ni le zoom ni la radio ni rien qui pourrait être bind et interférer » : la
    /// touche C est ignorée par les réglages du jeu et de la partie jusqu'à ce qu'elle soit
    /// relâchée. Rend vrai si la capture a été copiée (ou a essayé).
    fn copy_last_shot(&mut self, input: &Input) -> bool {
        let ctrl = input.held(KeyCode::ControlLeft) || input.held(KeyCode::ControlRight);
        if !ctrl || !input.pressed(KeyCode::KeyC) || self.binding.is_some() {
            return false;
        }
        // (v262) « Je dois pouvoir faire Ctrl+C partout dans le jeu avec mon screen » : la
        // dernière capture, dans tous les écrans et menus, tchat ouvert compris (sauf du
        // texte sélectionné dans le tchat : c'est lui qu'on copie), à tout moment. En jeu
        // (curseur capturé), seulement dans la minute qui suit (`SHOT_COPY_S`) : Ctrl et C y
        // servent aussi (courir et zoomer, s'accroupir et la radio). Pas en écrivant dans la
        // page d'un écran (Ctrl+C y est à la page).
        let Some(shot) = self
            .last_shot
            .as_ref()
            .filter(|s| !input.grabbed || self.time - s.at < SHOT_COPY_S)
        else {
            return false;
        };
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.chat.has_selection() || s.keyboard_on_screen())
        {
            return false;
        }
        let name = file_name(&shot.path);
        let (text, color) = match copy_rgba_to_clipboard(shot.width, shot.height, &shot.rgba) {
            Ok(()) => (
                format!("Capture copiée dans le presse-papier : {name}"),
                chat::GREY,
            ),
            Err(e) => {
                log::warn!("presse-papier : {e:#}");
                (format!("Copie impossible : {e}"), chat::RED)
            }
        };
        // Le C de Ctrl+C ne compte pour rien d'autre tant qu'il est tenu.
        self.keys.muted_key = Some(KeyCode::KeyC);
        match &mut self.session {
            Some(s) => {
                s.chat.say(text, color);
                s.keys.muted_key = Some(KeyCode::KeyC);
            }
            None => self.notify(text),
        }
        true
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), 4.0));
    }

    fn refresh_worlds(&mut self) {
        self.worlds = save::list_worlds(&self.paths.saves);
        self.selected_world = None;
        self.world_scroll = 0;
    }

    fn play(&mut self, dir: PathBuf) {
        self.world_key = None;
        self.joining = None;
        self.play_with(dir, true);
    }

    /// (v309) Ouvre le monde `dir` ; `far_origin` faux : partie FPS en ligne, tout est compté
    /// depuis l'origine de sa carte (v322 ; avant, depuis le centre du monde : voir
    /// `SessionConfig::far_origin`).
    fn play_with(&mut self, dir: PathBuf, far_origin: bool) {
        self.play_with_terrain(dir, far_origin, None);
    }

    /// (v330) `play_with`, avec la clé de terrain donnée par le relais d'un serveur de
    /// construction (sa copie du monde ne l'a pas).
    fn play_with_terrain(&mut self, dir: PathBuf, far_origin: bool, terrain: Option<u64>) {
        // Nouveau monde : rien de l'ancien ne doit rester à l'écran.
        self.session = None;
        self.played = true;
        // On joue : plus garant (le garant en attente ou un joueur reprend sans coupure).
        if self.garant.take().is_some() {
            self.accounts.room(minelib_net::client::Cmd::Leave);
        }
        self.announce_garant(false);
        // Le rendu est emprunté pendant l'image : on vide ses maillages en fin d'image.
        self.clear_meshes = true;
        let config = SessionConfig {
            far_origin,
            // (v322) Rouverte pour une partie FPS : depuis son origine (`rebase_world`).
            origin: self.next_origin.take(),
            terrain,
            ..self.config
        };
        match Session::open(dir, config) {
            Ok(mut s) => {
                s.voice_volumes = load_volumes(&self.paths.root.join("voice.txt"));
                s.sensitivity = self.options.sensitivity;
                s.sensitivity_fps = self.options.sensitivity_fps;
                s.fps_color = self.options.fps_color;
                s.skins.set_mine(self.my_skin.clone());
                s.pseudo = self.accounts.pseudo();
                s.volume = self.options.volume;
                s.voice_volume = self.options.volume_voice;
                s.set_screens_volume(self.options.volume_screens);
                s.keys = self.keys.clone();
                // (v370) Un monde enregistré en mode FPS, sous les 12 ans : dans son autre mode,
                // ou en créatif (`parental`).
                if s.game.mode == save::GameMode::Fps && !parental::fps() {
                    let back = s.saved_mode.take().unwrap_or(save::GameMode::Creative);
                    s.set_mode(back);
                    s.chat.say(
                        parental::refus("Le mode FPS", parental::Palier::Douze),
                        crate::chat::RED,
                    );
                }
                // Essais de l'interface : éditeur de lumières ouvert, première lumière choisie.
                if std::env::var("MINELIB_UI").is_ok_and(|v| v == "lumieres") {
                    s.light_editor.open = true;
                    s.light_editor.selected = (!s.lights.scene.is_empty()).then_some(0);
                }
                self.session = Some(s);
                self.screen = Screen::Playing;
                // (v445) Le monde qu'on rejoignait : sa partie existe, son chargement suit.
                if let Some(j) = &mut self.joining {
                    j.finish(self.time);
                    log::info!(
                        "rejoindre « {} » : partie ouverte {:.1} s après le clic",
                        j.name,
                        self.time - j.since
                    );
                }
            }
            Err(e) => self.join_failed(format!("Impossible d'ouvrir le monde : {e:#}")),
        }
    }

    /// (v233) Panneau des amis (accueil, menu Échap) : la liste redemandée au relais toutes
    /// les `friends::REFRESH_S` s tant qu'il est affiché.
    fn friends_refresh(&mut self) {
        if !self.accounts.logged_in() {
            self.friends_ui.asked = None;
            return;
        }
        if self
            .friends_ui
            .asked
            .is_none_or(|t| t.elapsed().as_secs_f32() >= friends::REFRESH_S)
        {
            self.friends_ui.asked = Some(std::time::Instant::now());
            self.accounts.room(minelib_net::client::Cmd::Friend {
                pseudo: String::new(),
                add: false,
            });
        }
    }

    /// (v233) Dessine le panneau des amis dans ce rectangle (après `friends_refresh`).
    #[allow(clippy::too_many_arguments)]
    fn friends_panel(
        c: &mut Ctx,
        input: &Input,
        st: &mut friends::FriendsUi,
        accounts: &account::Accounts,
        in_world: Option<u64>,
        note: Option<(&str, Option<&str>)>,
        rect: (f32, f32, f32, f32),
        time: f32,
    ) -> friends::FriendsAction {
        // (v449) Liaison directe : les amis avec qui elle peut se régler ici.
        let direct: Vec<(String, bool, bool)> = accounts
            .friends
            .iter()
            .filter_map(|(n, _)| {
                accounts
                    .direct_choice(n)
                    .map(|mine| (n.clone(), mine, mine && accounts.direct_linked(n)))
            })
            .collect();
        let view = friends::FriendsView {
            logged_in: accounts.logged_in(),
            friends: &accounts.friends,
            places: &accounts.friend_places,
            elsewhere: &accounts.friend_elsewhere,
            invites: &accounts.world_invites,
            requests: &accounts.friend_requests,
            invisible: accounts.invisible,
            in_world,
            note: note.map(|n| n.0),
            suggest: note.and_then(|n| n.1),
            direct: &direct,
        };
        let (x, y, w, h) = rect;
        friends::panel(c, input, st, &view, x, y, w, h, time)
    }

    /// (v233) Monde de construction en ligne où l'on est (on peut y inviter), et le message
    /// du panneau des amis s'il est récent. (v271) Avec le pseudo proposé pour un ami inconnu
    /// (bouton « Ajouter ») : le message reste alors 30 s, le temps de le lire.
    fn friends_context(&self) -> (Option<u64>, Option<(String, Option<String>)>) {
        let in_world = self
            .session
            .as_ref()
            .filter(|s| s.build.is_some())
            .and(self.current_room);
        let keep = if self.friends_suggest.is_some() { 30.0 } else { 6.0 };
        let note = self
            .friends_note
            .as_ref()
            .filter(|(_, t)| self.time - t < keep)
            .map(|(n, _)| (n.clone(), self.friends_suggest.clone()));
        (in_world, note)
    }

    /// (v231) Ce qui a été demandé dans le panneau des amis : rejoindre un monde (en quittant
    /// celui où l'on est), inviter, ajouter, accepter ou refuser une demande, retirer, devenir
    /// invisible, se connecter.
    fn friends_act(&mut self, action: friends::FriendsAction) {
        use minelib_net::client::Cmd;
        match action {
            friends::FriendsAction::None => {}
            friends::FriendsAction::Login => {
                self.after_login = self.screen;
                self.goto_account(account::Page::Welcome);
            }
            friends::FriendsAction::Add(p) => {
                // (v449) Accepter une demande : l'amitié est faite, la question de la liaison
                // directe se pose (si elle peut se régler avec lui ici).
                if self
                    .accounts
                    .friend_requests
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(&p))
                {
                    self.accounts.note_friend_accepted(&p);
                }
                // Accepter une demande, c'est l'ajouter aussi.
                self.accounts
                    .friend_requests
                    .retain(|r| !r.eq_ignore_ascii_case(&p));
                // (v271) Sa réponse sera dite dans le panneau (voir `friend_adding`).
                self.friend_adding = Some((p.clone(), self.time));
                self.friends_suggest = None;
                self.accounts.room(Cmd::Friend { pseudo: p, add: true });
            }
            friends::FriendsAction::Decline(p) => {
                self.accounts
                    .friend_requests
                    .retain(|r| !r.eq_ignore_ascii_case(&p));
                self.accounts.room(Cmd::FriendDecline(p));
            }
            friends::FriendsAction::Remove(p) => {
                // (v449) Retirer un ami coupe sa liaison directe.
                self.accounts.set_direct_choice(&p, false);
                self.accounts.room(Cmd::Friend { pseudo: p, add: false });
            }
            // (v449) Liaison directe : l'activer passe par la question ; la couper, non.
            friends::FriendsAction::Direct(p, true) => self.direct_ask = Some(p),
            friends::FriendsAction::Direct(p, false) => {
                self.accounts.set_direct_choice(&p, false);
                self.friends_note = Some((format!("Liaison directe avec {p} coupée."), self.time));
            }
            friends::FriendsAction::Invite(p) => self.accounts.room(Cmd::Invite(p)),
            friends::FriendsAction::Invisible(on) => {
                self.accounts.invisible = on;
                self.options.invisible = on;
                if let Err(e) = self.options.save(&self.paths.options) {
                    log::error!("options : {e:#}");
                }
                self.accounts.room(Cmd::Presence(on));
            }
            // (v242) Accepter (on rejoint son monde), refuser (il le sait), ignorer (il n'en
            // sait rien) : le relais la retire.
            friends::FriendsAction::Answer(i, reply) => {
                if i >= self.accounts.world_invites.len() {
                    return;
                }
                let inv = self.accounts.world_invites.remove(i);
                self.accounts.room(Cmd::InviteReply {
                    from: inv.from.clone(),
                    reply,
                });
                match reply {
                    minelib_net::proto::INVITE_ACCEPT if inv.open => {
                        self.friends_act(friends::FriendsAction::Join(inv.room));
                    }
                    minelib_net::proto::INVITE_DECLINE => {
                        self.friends_note =
                            Some((format!("Invitation de {} refusée.", inv.from), self.time));
                    }
                    _ => {}
                }
            }
            friends::FriendsAction::Join(room) => {
                // (v242) Les invitations dans ce monde sont acceptées (le relais les retire).
                let (done, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.accounts.world_invites)
                    .into_iter()
                    .partition(|i| i.open && i.room == room);
                self.accounts.world_invites = keep;
                // (v445) Le nom du monde, pour l'écran de chargement (`Joining`).
                let name = done.first().map_or_else(String::new, |i| i.name.clone());
                for inv in done {
                    self.accounts.room(Cmd::InviteReply {
                        from: inv.from,
                        reply: minelib_net::proto::INVITE_ACCEPT,
                    });
                }
                // Dans un monde : on le quitte d'abord (enregistré s'il est à nous).
                if self.session.is_some() {
                    self.leave_world();
                }
                // (v445) L'écran de chargement tout de suite (`Joining`), sous le nom du monde
                // de l'invitation s'il y en a une.
                self.start_joining(&name, "Connexion au monde");
                self.accounts.room(Cmd::Join(room));
                self.friends_note = Some(("Connexion au monde…".into(), self.time));
            }
        }
    }

    /// (v309) « Aucun problème jusqu'à 16,7 millions » : le joueur s'est éloigné de l'origine
    /// de sa partie (`Session::wants_rebase`) ; le monde est enregistré et rouvert, compté
    /// depuis une origine proche de lui (`session::origin_near`). L'écran de chargement le temps
    /// de recharger autour de lui ; le tchat et sa vitesse suivent.
    fn rebase_world(&mut self) {
        let Some(mut s) = self.session.take() else {
            return;
        };
        if let Err(e) = s.save() {
            log::error!("sauvegarde impossible avant de changer d'origine : {e:#}");
            self.session = Some(s);
            return;
        }
        let dir = s.dir.clone();
        let place = s.exact_place();
        // (v322) Une partie FPS demande son origine (celle de sa carte, ou du jeu de l'hôte de
        // la partie FPS du serveur) : la partie rouverte compte depuis elle.
        self.next_origin = s.take_rebase_origin();
        // (v318) Le tchat, la vitesse, et en ligne la connexion au serveur et ce qu'on en
        // sait : la partie rouverte les reprend (on ne quitte pas le serveur).
        let carry = s.take_carry();
        let online = carry.online();
        // (v330) La clé de terrain que le relais avait donnée (pas dans la copie du monde).
        let terrain = s.terrain_given;
        drop(s);
        log::info!(
            "loin de l'origine de la partie : rouverte depuis une origine plus proche (joueur en {:.1} / {:.1} / {:.1}){}",
            place[0],
            place[1],
            place[2],
            if online { ", sans quitter le serveur" } else { "" }
        );
        self.play_with_terrain(dir, true, terrain);
        if let Some(n) = &mut self.session {
            n.put_carry(carry);
            // (v322) Rouverte pour la partie FPS du serveur : on y entre.
            n.after_rebase();
        }
    }

    /// Enregistre et ferme le monde en cours.
    fn leave_world(&mut self) {
        self.current_room = None;
        self.joining = None;
        if let Some(mut s) = self.session.take() {
            // Partie en ligne : on la quitte ; un invité n'enregistre pas la carte de l'hôte.
            // Partie FPS en ligne : la carte ne change pas (sa signature non plus).
            // (La partie solo contre des bots n'est pas en ligne : le monde s'enregistre.)
            // (v243) La partie FPS d'un serveur de construction non plus : son monde à soi
            // s'enregistre.
            let online = s.ranked_match();
            let owner = s.build.as_ref().is_some_and(|b| b.is_owner());
            // (v462) Nos Évidés au monde qui les garde, avant de le quitter.
            s.evides_leave();
            if online || s.build.is_some() {
                self.accounts.room(minelib_net::client::Cmd::Leave);
            }
            self.accounts.forget_standby();
            s.flush_reports();
            // (v460) L'invité d'un monde de construction aussi : son inventaire, sa place, ses
            // écrans, dans sa copie du monde (`maps/…`), comme le fait déjà la sauvegarde
            // automatique toutes les 5 minutes, et la fermeture de la fenêtre. « Mon inventaire
            // n'a pas été sauvegardé avec la map quand j'ai déco reco » (Viendax, 6 décembre) :
            // Foxy, qui avait réveillé le monde de Fox (le jeu qui réveille un monde le
            // rejoint : invité), avait quitté le monde 4 min 48 s après la dernière sauvegarde
            // automatique ; il retrouvait l'inventaire d'avant. Les objets au sol et les
            // coffres restent au seul propriétaire (`Session::save`).
            if !online {
                if let Err(e) = s.save() {
                    log::error!("sauvegarde impossible : {e:#}");
                }
                if owner {
                    // (Fermé d'abord : sa copie peut changer de dossier.)
                    let dir = s.dir.clone();
                    drop(s);
                    self.keep_online_copy(&dir);
                }
            }
        }
        self.world_key = None;
        self.hosting = None;
        // Le rendu est emprunté pendant l'image : on vide ses maillages en fin d'image.
        self.clear_meshes = true;
        self.refresh_worlds();
        self.screen = Screen::Title;
    }

    fn select_pack(&mut self, renderer: &mut Renderer, info: &PackInfo) {
        // (v501) Un pack choisi est réessayé même s'il n'avait pas pu se lire (`pack_upkeep`).
        self.pack_refused = None;
        // (v501) En mode FPS, les textures du jeu sont obligatoires : le choix est gardé, et pris
        // en quittant le mode FPS (`pack_upkeep`).
        if self.fps_textures() {
            self.options.resource_pack = info.name.clone();
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
            self.notify(format!(
                "Mode FPS : les textures du jeu sont obligatoires ; « {} » reviendra en quittant le mode FPS.",
                info.name
            ));
            return;
        }
        match ResourcePack::open(info) {
            Ok(p) => {
                renderer.load_pack(&p);
                self.current_pack = p.name.clone();
                self.pack_loaded = Some(info.name.clone());
                self.options.resource_pack = info.name.clone();
                if let Err(e) = self.options.save(&self.paths.options) {
                    log::error!("options : {e:#}");
                }
            }
            Err(e) => self.notify(format!("Pack illisible : {e:#}")),
        }
    }

    /// (v501) « En gm fps, le pack de textures du jeu se charge obligatoirement, quoi qu'il
    /// arrive, et si on change de gm, il revient si on en avait mis un autre » ; « gm fps tout
    /// court, obligatoire aussi » (Viendax, 12 décembre) : en mode FPS (une partie en ligne,
    /// une carte contre des bots, `/gm fps` sur un serveur de construction), personne n'a
    /// d'autres textures que celles du jeu (des textures à soi pourraient faire voir à travers
    /// les murs ou mieux voir les autres).
    fn fps_textures(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.game.mode == save::GameMode::Fps)
    }

    /// (v501) Le pack que le rendu doit avoir (`pack_wanted`) : `None` pour celui du jeu, lu dans
    /// l'exécutable (toujours en mode FPS, `fps_textures`) ; sinon celui du joueur, s'il est
    /// encore là.
    fn wanted_pack(&self) -> Option<String> {
        pack_wanted(
            self.fps_textures(),
            &self.options.resource_pack,
            &self.packs,
        )
    }

    /// (v501) À chaque image : le rendu prend le pack voulu (`wanted_pack`) s'il ne l'a pas
    /// (en entrant dans le mode FPS, en le quittant). Un pack illisible n'est essayé qu'une fois
    /// (le rendu garde alors celui qu'il a).
    fn pack_upkeep(&mut self, renderer: &mut Renderer) {
        let want = self.wanted_pack();
        if self.pack_loaded == want || self.pack_refused.as_ref() == Some(&want) {
            return;
        }
        let pack = match want
            .as_ref()
            .and_then(|name| self.packs.iter().find(|p| &p.name == name))
        {
            Some(info) => ResourcePack::open(info),
            None => ResourcePack::builtin(),
        };
        match pack {
            Ok(p) => {
                log::info!(
                    "textures : « {} »{}",
                    p.name,
                    if want.is_none() {
                        " (celles du jeu)"
                    } else {
                        ""
                    }
                );
                renderer.load_pack(&p);
                self.current_pack = p.name.clone();
                self.pack_loaded = want;
            }
            Err(e) => {
                log::error!("pack « {} » : {e:#}", want.as_deref().unwrap_or("du jeu"));
                self.pack_refused = Some(want);
            }
        }
    }

    fn record_frame_time(&mut self, dt: f32) {
        self.frame_times.push_back(dt);
        let mut total: f32 = self.frame_times.iter().sum();
        while total > 1.0 && self.frame_times.len() > 1 {
            total -= self.frame_times.pop_front().unwrap_or(0.0);
        }
    }

    /// Limite d'images par seconde : variable MINELIB_FPS_MAX, sinon le réglage.
    fn fps_limit(&self) -> Option<f32> {
        let reglee = self
            .fps_max
            .or((self.options.fps_max > 0).then_some(self.options.fps_max as f32));
        // (v515) Un téléphone qui chauffe : 30 images par seconde au plus, le temps qu'il
        // refroidisse (`thermal_tick`).
        match (reglee, self.thermal_cap) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// (v515) « Les perfs sur iPhone pareil que sur PC » (Viendax, 12 décembre, 23 h 11) :
    /// toutes les 2 secondes, l'état thermique du téléphone (`minelib_platform::thermal_state`).
    /// Sur PC, l'état est toujours normal.
    /// (v526) « Au début j'étais à 60, tout va bien, puis chute : gère bien, je t'ai dit comme
    /// sur PC » (Viendax, 13 décembre) : chaud, l'image du monde est dessinée plus petite
    /// (`heat_policy`), comme la partie graphique intégrée d'un PC qui manque de marge, au lieu
    /// de passer à 30 images par seconde ; seulement à l'état critique, 30 images par seconde au
    /// plus en plus. Revenu normal ou tiède : comme avant.
    /// (v527) « Ça doit être pareil sur Android, les optis » : Android 11 et plus donne aussi son
    /// état thermique, dans la même échelle (`minelib_platform::android_thermal_level`) : le jeu
    /// y réagit pareil.
    fn thermal_tick(&mut self, dt: f32) {
        self.thermal.1 += dt;
        if self.thermal.1 < 2.0 {
            return;
        }
        self.thermal.1 = 0.0;
        let etat = minelib_platform::thermal_state();
        if etat == self.thermal.0 {
            return;
        }
        log::info!(
            "état thermique de l'appareil : {} (avant : {})",
            THERMAL_NAMES[etat.min(3) as usize],
            THERMAL_NAMES[self.thermal.0.min(3) as usize]
        );
        self.thermal.0 = etat;
        let (cap, chaleur) = heat_policy(etat);
        if cap.is_some() && self.thermal_cap.is_none() {
            self.notify(
                "Le téléphone est très chaud : 30 images par seconde le temps qu'il refroidisse",
            );
        }
        self.thermal_cap = cap;
        self.heat_scale = chaleur;
    }

    fn limit_fps(&mut self) {
        // (v215) À l'accueil et dans le menu Échap (et tout ce qu'on ouvre depuis lui) : pas
        // plus d'images par seconde que l'écran n'en affiche (avant : 120 hors du jeu, et
        // aucune limite dans le menu Échap). 120 si l'écran ne dit pas sa fréquence.
        let menu = self.session.is_none() || self.screen != Screen::Playing;
        let max = if menu {
            let screen = self.refresh_hz.filter(|h| *h >= 30.0).unwrap_or(120.0);
            Some(self.fps_limit().map_or(screen, |l| l.min(screen)))
        } else {
            self.fps_limit()
        };
        if let Some(max) = max {
            let _s = minelib_render::perf::scope("limiteur de FPS (attente voulue)");
            let target = Duration::from_secs_f32(1.0 / max);
            loop {
                let elapsed = self.frame_start.elapsed();
                if elapsed >= target {
                    break;
                }
                let left = target - elapsed;
                // (v515) Sur téléphone, pas d'attente active (elle tient un cœur occupé et fait
                // chauffer) : le reste en sommeil, à une milliseconde près.
                if minelib_platform::MOBILE {
                    std::thread::sleep(left);
                    break;
                }
                if left > Duration::from_millis(2) {
                    std::thread::sleep(left - Duration::from_millis(1));
                } else {
                    std::hint::spin_loop();
                }
            }
        }
        self.frame_start = Instant::now();
    }

    // ------------------------------------------------------------ écrans

    fn title_screen(&mut self, input: &Input, size: (u32, u32)) {
        // (v449) Liaison directe ami par ami : la question, quand elle est à poser.
        if self.direct_ask.is_none() {
            self.direct_ask = self.accounts.take_direct_ask();
        }
        if self.direct_ask.is_some() {
            self.direct_ask_screen(input, size, false);
            return;
        }
        self.friends_refresh();
        let (in_world, note) = self.friends_context();
        let time = self.time;
        // (v510) Sur téléphone : rangé pour lui (une colonne qui défile).
        if menu::telephone() {
            self.title_screen_telephone(input, size, in_world, note);
            return;
        }
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        // (v233) Module d'amis à droite (comme celui du lobby FPS), sous le bouton du compte ;
        // le menu reste au milieu tant qu'il a la place.
        let pw = friends::panel_width(&c);
        let px = c.w - pw - 6.0 * s;
        let rect = (px, 30.0 * s, pw, c.h - 48.0 * s);
        let friends_action = Self::friends_panel(
            &mut c,
            input,
            &mut self.friends_ui,
            &self.accounts,
            in_world,
            note.as_ref().map(|(n, p)| (n.as_str(), p.as_deref())),
            rect,
            time,
        );
        let cx = (c.w / 2.0).min(px - 112.0 * s);
        let logo = s * 4.0;
        // (v414) Le nom aux couleurs du logo, comme dans le lanceur.
        c.logo_title("MINELIB", cx, c.h * 0.18, logo);
        let sub = "moteur voxel en Rust";
        let tw = Ui::text_width(sub, s);
        c.ui.text(cx - tw / 2.0, c.h * 0.18 + 36.0 * s, s, GREY, sub);
        let mut y = c.h * 0.42;
        let step = 24.0 * s;
        let solo = c.button("Solo", cx, y, 200.0, true);
        y += step;
        let multi = c.button("Multijoueur", cx, y, 200.0, true);
        // Compte, en haut à droite : pseudo connecté ou invitation à se connecter.
        let account_label = match &self.accounts.account {
            Some(a) => format!("Compte : {}", a.pseudo),
            None => "Hors ligne - Se connecter".to_string(),
        };
        let aw = (Ui::text_width(&account_label, s) / s + 16.0).max(100.0);
        let account = c.button(
            &account_label,
            c.w - (aw / 2.0 + 6.0) * s,
            6.0 * s,
            aw,
            true,
        );
        y += step;
        let settings = c.button("Paramètres", cx, y, 200.0, true);
        y += step * 1.5;
        let quit = c.button("Quitter le jeu", cx, y, 200.0, true);
        // (v319) Le bas du dernier bouton : les questions d'en bas à gauche restent dessous.
        let buttons_bottom = y + 20.0 * s;
        let ds = (s / 2.0).floor().max(1.0);
        // Version et état (à jour, mise à jour disponible…), bien lisible.
        let (line, color) = self.updater.line();
        c.ui.text(4.0 * s, c.h - 12.0 * s, s, color, line);
        // Nouvelle version publiée : bouton tout en bas à gauche, au-dessus de la version
        // (pas pendant une partie en cours dans cette version).
        let mut do_update = false;
        if let (Some(r), None) = (&self.updater.available, self.updater.hold) {
            let label = format!("Mettre à jour (v{})", r.version);
            do_update = c.button(
                &label,
                4.0 * s + 70.0 * s,
                c.h - 38.0 * s,
                140.0,
                !self.updater.busy(),
            );
        }
        if let Some(t) = &self.updater.status {
            c.ui.text(4.0 * s, c.h - 50.0 * s, ds, update::ORANGE, t.clone());
        }
        // (v319) Les deux questions qui suivent (une seule fois chacune) : en bas à gauche,
        // entre le dernier bouton et la version (« plus bas le message à gauche » : à 110 fois
        // l'échelle du bas, le titre passait sur « Paramètres » dès que la fenêtre fait moins
        // de 376 fois l'échelle de haut, 900 pixels compris), ses lignes espacées. Pas pendant
        // qu'une mise à jour est proposée : son bouton est à cette place (la question revient
        // après).
        let ask = self.updater.available.is_none() && self.updater.status.is_none();
        let question = |c: &mut Ctx<'_>, title: &str, lines: &[&str]| -> (bool, bool) {
            let lines_y = 11.0 * s;
            let buttons_y = lines_y + lines.len() as f32 * 10.0 * ds + 6.0 * s;
            let height = buttons_y + 20.0 * s;
            let (top, bottom) = (buttons_bottom, c.h - 12.0 * s);
            // Au pixel près : un texte posé entre deux pixels prend un trait de la lettre
            // voisine dans l'image des lettres.
            let y0 = if bottom - top >= height {
                top + (bottom - top - height) / 2.0
            } else {
                bottom - height - 2.0 * s
            }
            .round();
            c.ui.text(4.0 * s, y0, s, WHITE, title);
            for (i, line) in lines.iter().enumerate() {
                c.ui
                    .text(4.0 * s, y0 + lines_y + i as f32 * 10.0 * ds, ds, GREY, *line);
            }
            let yes = c.button("Oui", 4.0 * s + 33.0 * s, y0 + buttons_y, 66.0, true);
            let no = c.button("Non", 4.0 * s + 105.0 * s, y0 + buttons_y, 66.0, true);
            (yes, no)
        };
        // (v307) Une seule fois, en bas à gauche : partager son journal réseau ? La
        // réponse se change ensuite dans Paramètres → Paramètres avancés.
        let mut share_answer = None;
        if ask && self.options.share_netlog.is_none() {
            let (yes, no) = question(
                &mut c,
                "Aider à corriger le réseau du jeu ?",
                &[
                    "Partager des lignes sur l'état de ton réseau avec le relais :",
                    "ni pseudo, ni adresse. Se change dans Paramètres avancés.",
                ],
            );
            if yes {
                share_answer = Some(true);
            }
            if no {
                share_answer = Some(false);
            }
        }
        // (v487) « Enlève la proposition d'être relais au démarrage du jeu » (Viendax) : la
        // question « Relayer pour les autres joueurs ? » (v308) n'est plus posée. Sans
        // réponse, le jeu ne relaie pas (comme « non ») ; le réglage reste dans Paramètres →
        // Paramètres avancés, pour qui le veut.
        let credit = "Textures : VoxelArt Libre (CC BY 4.0 / CC0) - voir CREDITS.txt";
        let tw = Ui::text_width(credit, ds);
        c.ui.text(
            c.w - tw - 4.0 * s,
            c.h - 10.0 * ds - 2.0 * s,
            ds,
            GREY,
            credit,
        );
        self.title_actions(TitleActions {
            solo,
            multi,
            account,
            settings,
            quit,
            do_update,
            share_answer,
            friends_action,
        });
    }

    /// (v510) L'accueil sur téléphone : le nom du jeu, le compte, les quatre boutons (tout se
    /// voit sans défiler), puis plus bas les amis, la question du journal réseau, la mise à jour,
    /// la version et les crédits, l'un sous l'autre.
    fn title_screen_telephone(
        &mut self,
        input: &Input,
        size: (u32, u32),
        in_world: Option<u64>,
        note: Option<(String, Option<String>)>,
    ) {
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        let mut y = 8.0 * s;
        c.logo_title("MINELIB", cx, y, s * 3.0);
        let sub = "moteur voxel en Rust";
        c.ui.text(
            cx - Ui::text_width(sub, s) / 2.0,
            y + 27.0 * s,
            s,
            GREY,
            sub,
        );
        y += 42.0 * s;
        let account_label = match &self.accounts.account {
            Some(a) => format!("Compte : {}", a.pseudo),
            None => "Hors ligne - Se connecter".to_string(),
        };
        let bw = (c.w / s - 16.0).min(220.0);
        let account = c.button(&account_label, cx, y, bw, true);
        y += 26.0 * s;
        let step = 24.0 * s;
        let solo = c.button("Solo", cx, y, bw, true);
        y += step;
        let multi = c.button("Multijoueur", cx, y, bw, true);
        y += step;
        let settings = c.button("Paramètres", cx, y, bw, true);
        y += step;
        let quit = c.button("Quitter le jeu", cx, y, bw, true);
        y += 32.0 * s;
        // Les amis : en dessous, sur toute la largeur (connecté : sans compte, le bouton du
        // compte suffit).
        let mut friends_action = friends::FriendsAction::None;
        if self.accounts.logged_in() {
            let pw = (c.w - 12.0 * s).min(320.0 * s);
            let rect = ((c.w - pw) / 2.0, y, pw, 150.0 * s);
            friends_action = Self::friends_panel(
                &mut c,
                input,
                &mut self.friends_ui,
                &self.accounts,
                in_world,
                note.as_ref().map(|(n, p)| (n.as_str(), p.as_deref())),
                rect,
                time,
            );
            y += 150.0 * s + 10.0 * s;
        }
        // La mise à jour publiée (pas pendant une partie en cours dans cette version).
        let mut do_update = false;
        if let (Some(r), None) = (&self.updater.available, self.updater.hold) {
            let label = format!("Mettre à jour (v{})", r.version);
            do_update = c.button(&label, cx, y, bw, !self.updater.busy());
            y += 26.0 * s;
        }
        if let Some(t) = &self.updater.status {
            y += c.text_center_wrapped(t, y, ds, 10.0 * ds, update::ORANGE) as f32 * 10.0 * ds;
            y += 4.0 * s;
        }
        // (v307) La question du journal réseau, une seule fois.
        let mut share_answer = None;
        if self.updater.available.is_none()
            && self.updater.status.is_none()
            && self.options.share_netlog.is_none()
        {
            y += c.text_center_wrapped("Aider à corriger le réseau du jeu ?", y, s, 11.0 * s, WHITE)
                as f32
                * 11.0
                * s;
            let lines = "Partager des lignes sur l'état de ton réseau avec le relais : ni pseudo, \
                         ni adresse. Se change dans Paramètres avancés.";
            y += 2.0 * s;
            y += c.text_center_wrapped(lines, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds;
            y += 4.0 * s;
            if c.button("Oui", cx - 52.0 * s, y, 96.0, true) {
                share_answer = Some(true);
            }
            if c.button("Non", cx + 52.0 * s, y, 96.0, true) {
                share_answer = Some(false);
            }
            y += 30.0 * s;
        }
        let (line, color) = self.updater.line();
        y += c.text_center_wrapped(&line, y, ds, 10.0 * ds, color) as f32 * 10.0 * ds;
        y += 2.0 * s;
        let credit = "Textures : VoxelArt Libre (CC BY 4.0 / CC0) - voir CREDITS.txt";
        y += c.text_center_wrapped(credit, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds;
        c.contenu(y);
        drop(c);
        self.title_actions(TitleActions {
            solo,
            multi,
            account,
            settings,
            quit,
            do_update,
            share_answer,
            friends_action,
        });
    }

    /// (v510) Ce qu'on a choisi à l'accueil (sur PC comme sur téléphone).
    fn title_actions(&mut self, a: TitleActions) {
        let TitleActions {
            solo,
            multi,
            account,
            settings,
            quit,
            do_update,
            share_answer,
            friends_action,
        } = a;
        if let Some(yes) = share_answer {
            self.options.share_netlog = Some(yes);
            minelib_net::netlog::set_share(yes);
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
        }
        if solo {
            self.refresh_worlds();
            self.screen = Screen::Solo;
        }
        if multi {
            if self.accounts.logged_in() {
                self.screen = Screen::Multiplayer;
            } else {
                self.after_login = Screen::Multiplayer;
                self.goto_account(account::Page::Welcome);
            }
        }
        self.friends_act(friends_action);
        if account {
            if self.accounts.logged_in() {
                self.after_login = Screen::Title;
                self.goto_account(account::Page::Profile);
            } else {
                self.after_login = Screen::Title;
                self.goto_account(account::Page::Welcome);
            }
        }
        if settings {
            self.settings_return = Screen::Title;
            self.screen = Screen::Settings;
        }
        if do_update {
            self.updater.start();
        }
        if quit {
            self.request_quit(false);
        }
    }

    /// (v459) Le jeu se ferme (`update` : pour redémarrer sur une mise à jour). La partie en
    /// cours est enregistrée comme avant (`save_for_exit`), puis le relais de ce PC range ses
    /// mondes : ceux qui ont un relais de secours lui sont confiés, les autres s'endorment, et
    /// leur nouvelle version part au dépôt avec le bail rendu (`Closing`). Sans rien à
    /// attendre, le jeu se ferme tout de suite, comme avant.
    fn request_quit(&mut self, update: bool) {
        // (v495) Le redémarrage demandé par le joueur (`request_restart`), pour cette fermeture.
        let relaunch = std::mem::take(&mut self.relaunch_asked) && !update;
        if self.closing.is_some() {
            return;
        }
        // (v460) Un jeu lancé pendant la fermeture l'attendra.
        update::note_closing(&self.paths.root);
        self.save_for_exit();
        // (v466) Un monde public repris par le relais de secours de ce jeu : son fil s'arrête
        // d'abord (le monde est confié à un autre relais de secours, ou passe au relais de ce PC),
        // pour que sa suite parte au dépôt avec les autres mondes.
        if let Some(w) = self.garant_worker.take() {
            w.finish();
        }
        self.adopt_repris();
        let away = self.accounts.put_away_relay();
        let min = if away.handed > 0 {
            Duration::from_millis(300)
        } else {
            Duration::ZERO
        };
        if away.left > 0 {
            log::info!(
                "fermeture du jeu : {} monde(s) à poser au dépôt d'abord ({} s au plus)",
                away.left,
                CLOSING_MAX.as_secs()
            );
        }
        self.closing = Some(Closing {
            since: Instant::now(),
            update,
            relaunch,
            left: away.left,
            min,
            done: false,
            hide_asked: false,
            hidden: false,
            minimized: false,
        });
        self.closing_tick();
    }

    /// (v495) Le joueur redémarre le jeu (le bouton ↻ d'une option qui ne compte qu'au prochain
    /// lancement, comme la carte graphique) : ses options enregistrées, puis la même fermeture
    /// que d'habitude (la partie enregistrée, les mondes rangés), et le jeu se relance.
    fn request_restart(&mut self) {
        if let Err(e) = self.options.save(&self.paths.options) {
            log::error!("options : {e:#}");
        }
        log::info!("redémarrage du jeu demandé (une option qui compte au prochain lancement)");
        self.relaunch_asked = true;
        self.request_quit(false);
    }

    /// (v459) À chaque image pendant la fermeture : fini quand le relais a tout rangé (ou au
    /// bout de `CLOSING_MAX`) ; le jeu se ferme alors (une mise à jour, elle, redémarre).
    fn closing_tick(&mut self) {
        let Some(c) = &mut self.closing else {
            return;
        };
        if c.done {
            return;
        }
        c.left = self.accounts.relay_worlds_out();
        let t = c.since.elapsed();
        if (c.left == 0 && t >= c.min) || t >= CLOSING_MAX {
            c.done = true;
            if c.left > 0 {
                log::warn!(
                    "fermeture du jeu : {} monde(s) pas encore posé(s) au dépôt après {} s ; ils le \
                     seront au prochain lancement",
                    c.left,
                    t.as_secs()
                );
            } else if t >= Duration::from_millis(500) {
                log::info!(
                    "fermeture du jeu : mondes rangés en {:.1} s{}",
                    t.as_secs_f32(),
                    if c.hidden { " (fenêtre déjà fermée)" } else { "" }
                );
            }
            if !c.update && !c.relaunch {
                self.quit = true;
            }
        }
    }

    /// (v459) L'écran de la fermeture du jeu, pendant que les mondes partent au dépôt.
    fn closing_screen(&mut self, input: &Input, size: (u32, u32)) {
        let Some(cl) = &self.closing else {
            return;
        };
        let (update, left, relaunch) = (cl.update, cl.left, cl.relaunch);
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        let title = if update {
            "Mise à jour : redémarrage…"
        } else if relaunch {
            "Redémarrage du jeu…"
        } else {
            "Fermeture du jeu…"
        };
        // (v510) Sur téléphone : plus haut (tout se voit sans défiler).
        let haut = if menu::telephone() {
            30.0 * s
        } else {
            c.h * 0.42
        };
        c.text_center(title, haut, s * 2.0, WHITE);
        if left > 0 {
            let what = if left == 1 {
                "Le monde part au dépôt, pour se rouvrir ailleurs avec ce qui y a été fait."
                    .to_string()
            } else {
                format!(
                    "{left} mondes partent au dépôt, pour se rouvrir ailleurs avec ce qui y a été fait."
                )
            };
            // (v495) Coupées en lignes à la largeur de la fenêtre : la seconde phrase sortait
            // de l'écran (capture de Viendax, 1 920 pixels de large).
            let line_h = 12.0 * s;
            let mut y = haut + 22.0 * s;
            y += c.text_center_wrapped(&what, y, s, line_h, GREY) as f32 * line_h + 2.0 * s;
            if !update && !relaunch {
                c.text_center_wrapped(
                    "Clique encore sur la croix pour fermer tout de suite : le monde finit de \
                     partir sans la fenêtre.",
                    y,
                    s,
                    line_h,
                    GREY,
                );
            }
        }
    }
    fn host_pick_screen(&mut self, input: &Input, size: (u32, u32)) {
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        // (v510) Sur téléphone : tous les mondes (la toile défile), « Retour » dessous.
        let tel = menu::telephone();
        c.text_center(
            "Ouvrir un monde en construction en ligne",
            if tel { 8.0 * s } else { 12.0 * s },
            s * 2.0,
            WHITE,
        );
        let list_w = if tel {
            (c.w - 12.0 * s).min(360.0 * s)
        } else {
            280.0 * s
        };
        let list_x = (c.w - list_w) / 2.0;
        let list_y = if tel { 30.0 * s } else { 36.0 * s };
        let row_h = 24.0 * s;
        let list_h = if tel {
            self.worlds.len().max(1) as f32 * row_h + 4.0 * s
        } else {
            (c.h - 64.0 * s - list_y).max(row_h)
        };
        c.frame(list_x, list_y, list_w, list_h);
        let ds = c.ds();
        c.text_center(
            "Le monde est envoyé au relais : les joueurs le téléchargent en rejoignant.",
            list_y + list_h + 4.0 * s,
            ds,
            GREY,
        );
        // (v325) Chaque ouverture : un nouveau serveur, sur une copie à part.
        c.text_center(
            "Un nouveau serveur, sur une copie à part : ton monde solo ne change pas.",
            list_y + list_h + 4.0 * s + 10.0 * ds,
            ds,
            GREY,
        );
        let visible = ((list_h - 4.0 * s) / row_h).floor() as usize;
        let mut chosen = None;
        // (v495) Les mondes Minecraft aussi (même gardés en zip, décompressés par la liste) :
        // convertis au lancement, puis ouverts en serveur comme les autres.
        let converting = self.host_converting.is_some();
        for (i, w) in self.worlds.iter().take(visible).enumerate() {
            let y = list_y + 2.0 * s + i as f32 * row_h;
            let detail = if w.minecraft {
                "Monde Minecraft   -   converti au lancement (originaux conservés)".to_string()
            } else {
                format!("graine {}", w.meta.seed_label())
            };
            if c.list_row(
                list_x + 2.0 * s,
                y,
                list_w - 4.0 * s,
                row_h - s,
                &w.meta.name,
                &detail,
                false,
            ) && !converting
            {
                chosen = Some((w.dir.clone(), w.minecraft, w.meta.name.clone()));
            }
        }
        if let Some((_, name)) = &self.host_converting {
            c.dim(0.6);
            c.text_center(
                &format!("Conversion de « {name} » (monde Minecraft)…"),
                c.h * 0.45,
                s,
                WHITE,
            );
        }
        let back_y = if tel {
            list_y + list_h + 4.0 * s + 20.0 * ds + 6.0 * s
        } else {
            c.h - 28.0 * s
        };
        let back = c.button("Retour", c.w / 2.0, back_y, 150.0, !converting);
        if tel {
            c.contenu(back_y + 24.0 * s);
        }
        // La conversion se fait à l'image suivante : le mot « Conversion… » est déjà affiché.
        if self.host_converting.is_some() {
            if !self.host_convert_shown {
                self.host_convert_shown = true;
                return;
            }
            self.host_convert_shown = false;
            if let Some((dir, name)) = self.host_converting.take() {
                match save::convert_minecraft(&dir) {
                    Ok(()) => {
                        self.refresh_worlds();
                        self.host_build(dir);
                    }
                    Err(e) => self.notify(format!("Conversion de « {name} » impossible : {e:#}")),
                }
            }
            return;
        }
        match chosen {
            Some((dir, true, name)) => self.host_converting = Some((dir, name)),
            Some((dir, false, _)) => self.host_build(dir),
            None if back || input.pressed(KeyCode::Escape) => {
                self.screen = Screen::Servers(multiplayer::Kind::Build);
            }
            None => {}
        }
    }

    fn goto_account(&mut self, page: account::Page) {
        self.accounts.enter(page);
        self.screen = Screen::Account(page);
    }

    fn account_screen(&mut self, input: &Input, size: (u32, u32), page: account::Page) {
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        match self.accounts.screen(&mut c, input, page, time) {
            account::Outcome::None => {}
            account::Outcome::Goto(p) => self.goto_account(p),
            account::Outcome::Leave => {
                // Hors ligne : seulement le solo.
                let target = if self.accounts.logged_in() {
                    self.after_login
                } else {
                    Screen::Title
                };
                self.after_login = Screen::Title;
                self.screen = target;
                if let Screen::Servers(kind) = target {
                    self.accounts.refresh_servers(kind as u8);
                }
            }
        }
    }

    /// (v505) Les familles du FPS en ligne, à chaque image : le fichier du compte, la partie
    /// en cours et sa manche, ce qui a commandé le jeu, la forme des gestes, ce que la partie
    /// permet (`familles::Filtre`), la famille déclarée à chaque pas et celle qui cherche, les
    /// messages.
    fn familles_image(&mut self, input: &Input, dt: f32, interface: bool) -> familles::Filtre {
        let now = familles::maintenant();
        // Le fichier du compte connecté : relu quand il change, écrit quand il y a du neuf.
        let pseudo = self.accounts.pseudo();
        if pseudo != self.familles_de {
            self.familles_de = pseudo.clone();
            let texte = self
                .accounts
                .familles_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            self.familles.lire(&texte);
        }
        if std::mem::take(&mut self.familles.a_ecrire) {
            if let Some(p) = self.accounts.familles_path() {
                if let Some(d) = p.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(p, self.familles.ecrire());
            }
        }
        // La partie FPS en ligne où l'on est, et sa famille (dite par le relais).
        let partie = self
            .session
            .as_ref()
            .filter(|s| s.ranked_match())
            .and(self.accounts.famille_partie)
            .map(|(room, f, _, _)| (room, f));
        self.familles.entre(partie);
        // Une manche commence (la première aussi, après l'échauffement) : l'appareil plus fort
        // qui a servi en dernier commande.
        let manche = partie.and_then(|(room, _)| {
            let n = self.session.as_ref()?.net.as_ref()?;
            n.in_progress().then(|| (room, n.hud().round))
        });
        if manche.is_some() && manche != self.familles_manche {
            self.familles.nouvelle_manche(now);
        }
        self.familles_manche = manche;
        // La forme des gestes : les départs des joysticks tactiles, le stick de la manette.
        if let Some(s) = &mut self.session {
            for p in s.take_touch_starts() {
                self.familles.gestes.pose(p);
            }
        }
        if !interface {
            if let Some(pad) = input.pad.as_ref().filter(|p| p.used()) {
                self.familles.gestes.stick(pad.left);
            }
        }
        let keys = &self.keys;
        let usage = self
            .familles
            .usage(input, |k| familles::controle(keys, k), dt);
        let filtre = self
            .familles
            .image(usage, self.options.play_style, interface);
        // Déclarée à chaque pas ; celle qui cherche, dite au relais.
        let declaree = self.familles.declaree();
        if let Some(n) = self.session.as_mut().and_then(|s| s.net.as_mut()) {
            n.set_famille(declaree);
        }
        let recherche = self.familles.recherche(self.options.play_style, now);
        self.accounts.set_famille(recherche);
        for m in self.familles.messages() {
            match &mut self.session {
                Some(s) => s.chat.say(m, chat::YELLOW),
                None => self.notify(m),
            }
        }
        filtre
    }

    /// Événements de partie en ligne reçus du relais.
    fn handle_game_events(&mut self) {
        use minelib_net::client::{Cmd, Event};
        // (v231) Demandes d'ami pas encore annoncées (reçues en jeu, ou hors ligne).
        let new = std::mem::take(&mut self.accounts.new_requests);
        if !new.is_empty() {
            let t = match (new.as_slice(), self.session.is_some()) {
                ([one], true) => format!("{one} veut être ton ami (Échap : Accepter)."),
                ([one], false) => format!("{one} veut être ton ami."),
                (more, true) => format!("{} demandes d'ami (Échap).", more.len()),
                (more, false) => format!("{} demandes d'ami.", more.len()),
            };
            if let Some(s) = &mut self.session {
                s.chat.say(t.clone(), chat::YELLOW);
            }
            self.notify(t);
        }
        for e in std::mem::take(&mut self.accounts.game_events) {
            // Garant indépendant (au menu) : ses événements de partie.
            if self.session.is_none() && self.garant.is_some() {
                match &e {
                    Event::PeerJoined { .. }
                    | Event::PeerLeft(_)
                    | Event::FromPeer { .. }
                    | Event::Witness { .. }
                    | Event::FromHost(_)
                    | Event::Fast(_)
                    | Event::Promoted { .. }
                    | Event::HostChanged(_)
                    | Event::BackupIs(_)
                    | Event::RoomFamily { .. } => {
                        if let Some(g) = &mut self.garant {
                            g.event(&e);
                        }
                        continue;
                    }
                    Event::Evidence {
                        case,
                        part,
                        of,
                        data,
                    } => {
                        if let Some(g) = &mut self.garant {
                            g.evidence(*case, *part, *of, data);
                        }
                        continue;
                    }
                    Event::RoomClosed => {
                        self.garant = None;
                        continue;
                    }
                    _ => {}
                }
            }
            // Troisième garant : arbitre entre un vérificateur et un hôte (au menu seulement ;
            // sinon le relais fera sans lui).
            if let Event::Arbitrate { case, map_sig, map } = &e {
                if self.session.is_none() && self.searching.is_none() && self.garant.is_none() {
                    if let Some(link) = self.accounts.link.clone() {
                        let dir = self.local_map(map_sig);
                        if dir.is_none() {
                            self.accounts.room(Cmd::DownloadMap(*map_sig));
                        }
                        self.garant = Some(garant::Garant::arbiter(
                            *case,
                            *map_sig,
                            map.clone(),
                            link,
                            dir,
                        ));
                    }
                }
                continue;
            }
            if let Event::GarantTask {
                room,
                map_sig,
                map,
                members,
                standby,
            } = &e
            {
                if self.session.is_some() || self.searching.is_some() {
                    self.accounts.room(Cmd::Leave);
                    continue;
                }
                let Some(link) = self.accounts.link.clone() else {
                    continue;
                };
                let dir = self.local_map(map_sig);
                if dir.is_none() {
                    self.accounts.room(Cmd::DownloadMap(*map_sig));
                }
                self.garant = Some(garant::Garant::new(
                    *room,
                    *map_sig,
                    map.clone(),
                    members.clone(),
                    *standby,
                    link,
                    self.accounts.pseudo(),
                    dir,
                ));
                continue;
            }
            match &e {
                // (v330) La clé de terrain du monde où l'on entre (pas dans sa carte).
                Event::WorldTerrain(t) => self.world_terrain = (*t != 0).then_some(*t),
                // (v325) Le monde de construction où l'on entre : celui qu'on ouvre ou réveille
                // est gardé, dès maintenant, par la copie où l'on joue.
                Event::World(key) => {
                    let relay = self.accounts.relay_hex();
                    if let Some(h) = &self.hosting {
                        online_copies::keep(&self.paths.root, &relay, key, &h.dir);
                    }
                    self.world_key = Some((relay, key.clone()));
                }
                // (v325) Monde pas ouvert (ou pas réveillé) : on n'y reste pas ; une copie
                // toute neuve, où l'on n'a rien fait, est oubliée.
                Event::HostRefused(m) => {
                    self.limit_ask = None;
                    if let Some(h) = self.hosting.take() {
                        if self.session.as_ref().is_some_and(|s| s.dir == h.dir) {
                            self.session = None;
                            self.clear_meshes = true;
                            self.current_room = None;
                            self.world_key = None;
                            self.screen = Screen::Servers(multiplayer::Kind::Build);
                            self.accounts.refresh_servers(multiplayer::Kind::Build as u8);
                        }
                        if h.fresh && online_copies::is_copy(&self.paths.root, &h.dir) {
                            let _ = std::fs::remove_dir_all(&h.dir);
                        }
                    }
                    self.join_failed(m.clone());
                }
                // (v326) Ce nouveau monde ne s'ouvre qu'en supprimant le plus ancien endormi :
                // on n'y reste pas, la copie attend la confirmation du joueur.
                Event::WorldLimit { world, name, totp } => {
                    self.joining = None;
                    if let Some(h) = self.hosting.take() {
                        if self.session.as_ref().is_some_and(|s| s.dir == h.dir) {
                            self.session = None;
                            self.clear_meshes = true;
                            self.current_room = None;
                            self.world_key = None;
                        }
                        let again = self.limit_ask.take();
                        let wrong = again
                            .as_ref()
                            .is_some_and(|a| a.sent_code && a.world == *world);
                        self.limit_ask = Some(LimitAsk {
                            dir: h.dir,
                            fresh: h.fresh,
                            map: h.upload.1,
                            world: world.clone(),
                            name: name.clone(),
                            totp: *totp,
                            code: String::new(),
                            wrong,
                            sent_code: false,
                        });
                        self.screen = Screen::WorldLimit;
                    }
                }
                // (v445) Un réveil abandonné (Échap sur l'écran de chargement) a ouvert le monde
                // quand même : on en repart.
                Event::Hosted(room)
                    if self.join_cancelled && self.searching.is_none() && self.session.is_none() =>
                {
                    log::info!("partie {room} ouverte après l'abandon du joueur : on en repart");
                    self.join_cancelled = false;
                    self.hosting = None;
                    self.world_key = None;
                    self.accounts.room(Cmd::Leave);
                }
                Event::Hosted(room) => {
                    self.current_room = Some(*room);
                    // (v326) Le monde supprimé pour faire place : sa copie sur ce PC aussi.
                    if let Some(old) = self.hosting.as_ref().and_then(|h| h.replaced.clone()) {
                        online_copies::forget(&self.paths.root, &self.accounts.relay_hex(), &old);
                    }
                    self.limit_ask = None;
                    // (v325) Monde ouvert (ou réveillé) : sa météo (celle qu'un OP y a
                    // imposée, gardée par le relais), et le monde pour ceux qui le rejoignent.
                    let mut hosting = self.hosting.take();
                    // (v330) Réveillé depuis une copie sans clé de terrain : la partie s'ouvre
                    // maintenant, avec celle du relais ; s'il ne l'a pas, on n'y reste pas.
                    if let Some(h) = hosting.as_ref().filter(|h| h.deferred) {
                        let link = self.accounts.link.clone();
                        if let (Some(t), Some(link)) = (self.world_terrain, link) {
                            self.play_with_terrain(h.dir.clone(), true, Some(t));
                            self.attach_host_net(link);
                        }
                        if self.session.is_none() {
                            hosting = None;
                            self.current_room = None;
                            self.world_key = None;
                            self.accounts.room(Cmd::Leave);
                            self.join_failed(
                                "Le serveur ne connaît pas la graine de ce monde : son créateur \
                                 doit le réveiller.",
                            );
                        }
                    }
                    if let Some(h) = hosting {
                        self.accounts.room(Cmd::ServerAdmin {
                            action: minelib_net::proto::SERVER_WEATHER,
                            pseudo: String::new(),
                            reason: String::new(),
                        });
                        // (v328) Et ce qui vaut pour sa graine (son créateur la voit toujours).
                        self.accounts.room(Cmd::ServerAdmin {
                            action: minelib_net::proto::SERVER_SEED,
                            pseudo: String::new(),
                            reason: String::new(),
                        });
                        let (sig, name, bytes) = h.upload;
                        self.accounts.room(Cmd::UploadMap {
                            sig,
                            name,
                            bytes,
                            fps: false,
                        });
                    }
                    if let Some((sig, name, Some(dir))) = self.searching.take() {
                        self.fps_status = None;
                        self.mark_shared(sig);
                        self.host_world(dir.clone(), sig);
                        // La carte part au relais (s'il ne l'a pas) pour les suivants.
                        if let Ok(p) = fpsmap::package(&dir) {
                            self.accounts.room(Cmd::UploadMap {
                                sig,
                                name,
                                bytes: p.to_bytes(),
                                fps: true,
                            });
                        }
                        log::info!("partie FPS {room} ouverte, en attente de joueurs");
                    } else if let Some(s) = &mut self.session {
                        s.chat.say(
                            format!("Monde ouvert en ligne (partie n° {room})."),
                            chat::YELLOW,
                        );
                    }
                }
                // (v445) Un monde qu'on a renoncé à rejoindre (Échap sur l'écran de chargement)
                // s'ouvre quand même : on en repart (même si l'on joue entre-temps ailleurs).
                Event::Joined { room, .. } if self.join_cancelled && self.searching.is_none() => {
                    log::info!("partie {room} rejointe après l'abandon du joueur : on en repart");
                    self.join_cancelled = false;
                    self.accounts.room(Cmd::Leave);
                }
                Event::Joined {
                    map,
                    host,
                    map_sig,
                    room,
                } => {
                    self.current_room = Some(*room);
                    let fps = self.searching.is_some();
                    let searched = self.searching.take().and_then(|s| s.2);
                    let dir = searched.or_else(|| self.local_map(map_sig));
                    match dir {
                        Some(dir) if fps => {
                            self.fps_status = None;
                            self.mark_shared(*map_sig);
                            self.join_world(dir, *map_sig, host.clone());
                        }
                        Some(dir) => self.join_build(dir, host.clone()),
                        None => {
                            // Monde pas encore sur ce PC : on le télécharge d'abord.
                            self.join_step("Téléchargement de la carte", STEP_RUNNING);
                            self.fps_status = Some(format!("Téléchargement de « {map} »…"));
                            self.pending_build = Some((*map_sig, map.clone(), host.clone()));
                            self.accounts.room(Cmd::DownloadMap(*map_sig));
                        }
                    }
                }
                Event::PartyGo { room, map, map_sig } => {
                    // L'hôte du lobby lance : on le suit (même partie, même équipe).
                    if self.session.is_some() {
                        self.leave_world();
                    }
                    // (v445) La partie FPS prend la place d'un monde qu'on rejoignait.
                    self.joining = None;
                    self.garant = None;
                    let dir = self.local_map(map_sig);
                    self.searching = Some((*map_sig, map.clone(), dir.clone()));
                    self.screen = Screen::FpsHome;
                    if dir.is_some() {
                        self.fps_status = Some("On rejoint le lobby…".into());
                        self.accounts.room(Cmd::Join(*room));
                    } else {
                        self.party_go = Some(*room);
                        self.fps_status = Some("Téléchargement de la carte…".into());
                        self.accounts.room(Cmd::DownloadMap(*map_sig));
                    }
                }
                // (v505) La famille de la partie où l'on entre (`room` 0 : celle de sa
                // recherche). Le relais range ce joueur avec les clavier-souris pendant un temps
                // (une vue plus rapide qu'un stick, trop de changements) : son jeu le sait ; et
                // il lui dit pourquoi sa partie n'est pas de sa famille.
                Event::RoomFamily {
                    room,
                    famille,
                    raison,
                    jusqu_a,
                } => {
                    use minelib_net::proto as p;
                    if matches!(
                        *raison,
                        p::FAMILLE_RAISON_VUE | p::FAMILLE_RAISON_CHANGEMENTS
                    ) {
                        self.familles.force_clavier(*jusqu_a);
                    }
                    let pourquoi = match *raison {
                        p::FAMILLE_RAISON_GROUPE => Some(format!(
                            "Ton groupe joue {} : un de vous joue comme eux.",
                            familles::avec(*famille)
                        )),
                        p::FAMILLE_RAISON_VUE => Some(format!(
                            "Tu joues {} pendant encore {} : un garant a vu ta vue tourner plus \
                             vite qu'un stick alors que tu déclarais une manette.",
                            familles::avec(*famille),
                            familles::reste(*jusqu_a, familles::maintenant())
                        )),
                        p::FAMILLE_RAISON_CHANGEMENTS => Some(format!(
                            "Tu joues {} pendant encore {} : trop de changements de façon de \
                             jouer en pleine partie.",
                            familles::avec(*famille),
                            familles::reste(*jusqu_a, familles::maintenant())
                        )),
                        _ => None,
                    };
                    if let (Some(t), true) = (pourquoi, *room != 0) {
                        match &mut self.session {
                            Some(s) => s.chat.say(t, chat::YELLOW),
                            None => self.notify(t),
                        }
                    }
                }
                // (v446) File commune : une partie plus ancienne attend des joueurs sur la même
                // carte, chez un autre relais. On quitte la nôtre (elle attendait aussi) et on
                // y entre en visiteur ; si elle ne nous prend pas, la recherche reprend ici
                // (`take_search_again`).
                Event::SearchElsewhere {
                    relay_key,
                    relay_node,
                    relay_name,
                    room,
                    map,
                    map_sig,
                } => {
                    // (Notre partie attend encore : à l'échauffement. Commencée entre-temps,
                    // on y reste.)
                    let waiting = self.searching.is_some()
                        || self.session.as_ref().is_some_and(|s| {
                            s.ranked_match()
                                && s.net.as_ref().is_some_and(|n| {
                                    n.phase() == minelib_net::game::phase::WARMUP
                                })
                        });
                    let dir = self.local_map(map_sig);
                    if waiting && dir.is_some() && !self.accounts.visiting() {
                        if self.session.is_some() {
                            self.leave_world();
                        }
                        self.garant = None;
                        self.searching = Some((*map_sig, map.clone(), dir));
                        self.screen = Screen::FpsHome;
                        if self
                            .accounts
                            .visit(*relay_key, *relay_node, relay_name, *room, *map_sig)
                        {
                            self.fps_status = Some(format!(
                                "Des joueurs attendent sur le relais « {relay_name} » : on les \
                                 rejoint…"
                            ));
                        } else {
                            self.search_again();
                        }
                    }
                }
                Event::Skin { pseudo, png } => {
                    self.skin_flight
                        .retain(|(p, _)| !p.eq_ignore_ascii_case(pseudo));
                    if let Some(s) = &mut self.session {
                        if s.skins.received(pseudo, png) {
                            self.skin_later = Some(std::time::Instant::now());
                            self.skin_later_log.0 += 1;
                        }
                    }
                }
                // (v165) Ping avec le relais du monde (construction : montré aux autres).
                Event::Rtt(ms) => {
                    // (Réserve du quota TURN : l'aller-retour par le relais se calcule avec.)
                    account::set_world_rtt(*ms);
                    if let Some(b) = self.session.as_mut().and_then(|s| s.build.as_mut()) {
                        b.set_world_ping(*ms);
                    }
                }
                Event::SkinChanged(pseudo) => {
                    // En construction seulement (en FPS, le skin du début reste).
                    if let Some(s) = self.session.as_mut().filter(|s| s.build.is_some()) {
                        s.skins.forget(pseudo);
                    }
                }
                // (v231) Invitation dans le monde d'un ami : notification, et dans le tchat.
                Event::Invited { from, name, .. } => {
                    // (v233) Le module d'amis est sur l'accueil et dans le menu Échap.
                    let t = if self.session.is_some() {
                        format!("{from} t'invite dans « {name} » (Échap : Accepter).")
                    } else {
                        format!("{from} t'invite dans « {name} ».")
                    };
                    if let Some(s) = &mut self.session {
                        s.chat.say(t.clone(), chat::YELLOW);
                    }
                    self.notify(t);
                }
                Event::InviteSent(to) => {
                    // (v232) Hors ligne (ou invisible) : le relais la lui garde.
                    let online = self
                        .accounts
                        .friends
                        .iter()
                        .any(|(p, on)| *on && p.eq_ignore_ascii_case(to));
                    let t = if online {
                        format!("Invitation envoyée à {to}.")
                    } else {
                        format!("{to} n'est pas en ligne : l'invitation l'attendra.")
                    };
                    self.friends_note = Some((t, self.time));
                }
                // (v242) Une de nos invitations refusée.
                Event::InviteDeclined { by, name } => {
                    let t = format!("{by} a refusé ton invitation dans « {name} ».");
                    if let Some(s) = &mut self.session {
                        s.chat.say(t.clone(), chat::YELLOW);
                    }
                    self.notify(t);
                }
                // (v231) Demande d'ami acceptée.
                Event::FriendAdded { from, mutual } => {
                    // (v449) L'amitié est faite : la question de la liaison directe se
                    // pose au prochain menu (si elle peut se régler avec lui ici).
                    if *mutual {
                        self.accounts.note_friend_accepted(from);
                    }
                    let t = format!("{from} t'a ajouté aussi : vous êtes amis.");
                    if let Some(s) = &mut self.session {
                        s.chat.say(t.clone(), chat::YELLOW);
                    }
                    self.notify(t);
                }
                Event::PartyInvite(from) => {
                    let t = format!("{from} t'invite dans son lobby (Multijoueur → FPS).");
                    if let Some(s) = &mut self.session {
                        s.chat.say(t.clone(), chat::YELLOW);
                    }
                    self.notify(t);
                }
                Event::MapProgress(_, f, up) => {
                    if self.session.is_none() {
                        let what = if *up { "Envoi" } else { "Téléchargement" };
                        self.fps_status = Some(format!("{what} de la carte : {:.0} %", f * 100.0));
                        if !*up && self.pending_build.is_some() {
                            self.join_step("Téléchargement de la carte", format!("{:.0} %", f * 100.0));
                        }
                    }
                }
                Event::MapUploaded(sig) => {
                    log::info!("carte envoyée au relais");
                    // (v340) Carte ajoutée par « Ajouter une carte » : dans la liste de tous.
                    if let Some((_, name)) = self.map_adding.take_if(|(s, _)| s == sig) {
                        self.fps_status = Some(format!(
                            "« {name} » est dans la liste des cartes FPS de tous les joueurs."
                        ));
                        self.accounts.room(Cmd::Maps);
                    }
                }
                // (Dépôt) Réponse à `/fps certifplayer`.
                Event::CertifPlayer { pseudo, on, total } => {
                    if let Some(s) = &mut self.session {
                        s.chat.say(
                            if *on {
                                format!(
                                    "« {pseudo} » peut maintenant certifier les cartes \
                                     (/fps certif). {total} joueur(s) ont ce droit."
                                )
                            } else {
                                format!(
                                    "« {pseudo} » ne peut plus certifier les cartes. \
                                     {total} joueur(s) ont ce droit."
                                )
                            },
                            chat::LIGHT_PURPLE,
                        );
                    }
                }
                // (Dépôt) Ce compte a-t-il reçu le droit de certifier (demandé à la connexion).
                Event::CertifRight(ok) => {
                    cmdhelp::DELEGATE.store(*ok, std::sync::atomic::Ordering::Relaxed);
                }
                // (v340) Réponse du relais à `/fps certif`.
                Event::MapCertified { on, .. } => {
                    self.certif_asked = None;
                    if let Some(s) = &mut self.session {
                        s.chat.say(
                            if *on {
                                "Carte certifiée : elle passe en tête de la liste FPS de tous \
                                 les joueurs."
                            } else {
                                "Certification retirée : la carte reprend sa place parmi les \
                                 plus jouées."
                            },
                            chat::LIGHT_PURPLE,
                        );
                    }
                    self.accounts.room(Cmd::Maps);
                }
                Event::MapDownloaded { sig, bytes } => {
                    let name = self
                        .map_rows
                        .iter()
                        .find(|m| m.sig == *sig)
                        .map(|m| m.name.clone())
                        .or_else(|| self.pending_build.as_ref().map(|p| p.1.clone()))
                        .unwrap_or_else(|| "Carte".into());
                    let for_garant = self
                        .garant
                        .as_ref()
                        .is_some_and(|g| g.needs_map() && g.sig == *sig);
                    let name = if for_garant {
                        self.garant.as_ref().map_or(name, |g| g.map.clone())
                    } else {
                        name
                    };
                    match fpsmap::unpack(&self.paths.root.join("maps"), &name, bytes) {
                        Ok(dir) if for_garant => {
                            if let Some(g) = &mut self.garant {
                                g.set_dir(dir);
                            }
                        }
                        Ok(dir) => {
                            if let Some((_, _, host)) = self.pending_build.take() {
                                self.fps_status = None;
                                self.join_build(dir, host);
                            } else if self.solo_map_pending.as_ref().is_some_and(|p| p.0 == *sig)
                            {
                                // (v232) Solo → Cartes FPS : copiée dans ses mondes (jouée).
                                if let Some((sig, name, play)) = self.solo_map_pending.take() {
                                    self.solo_map_copied(&dir, &name, &sig, play);
                                }
                            } else if let Some(search) = &mut self.searching {
                                let players = fpsmap::load(&dir).players();
                                search.2 = Some(dir);
                                if let Some(room) = self.party_go.take() {
                                    self.fps_status = Some("On rejoint le lobby…".into());
                                    self.accounts.room(Cmd::Join(room));
                                } else {
                                    self.fps_status = Some("Recherche d'une partie…".into());
                                    self.accounts.room(Cmd::Search {
                                        map_sig: *sig,
                                        map: name,
                                        players,
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            self.fps_status = Some(format!("Carte illisible : {e:#}"));
                            // (v481) Celle du monde qu'on rejoignait : il ne s'ouvrira pas,
                            // l'écran de chargement s'en va (avant, il restait).
                            if !for_garant && self.pending_build.take().is_some() {
                                self.current_room = None;
                                self.accounts.room(Cmd::Leave);
                                self.join_failed(format!("Carte illisible : {e:#}"));
                            }
                        }
                    }
                }
                Event::MapFailed(sig, m) => {
                    self.searching = None;
                    self.solo_map_pending = None;
                    // (v340) Carte de « Ajouter une carte » refusée (trop grande…) : plus
                    // attendue.
                    if self.map_adding.as_ref().is_some_and(|(s, _)| s == sig) {
                        self.map_adding = None;
                    }
                    if self.pending_build.take().is_some() {
                        self.accounts.room(Cmd::Leave);
                    }
                    self.fps_status = Some(format!("Carte : {m}"));
                    self.join_failed(format!("Carte : {m}"));
                }
                Event::Reported(p) => {
                    if let Some(s) = &mut self.session {
                        s.chat.say(
                            format!("{p} est signalé : tu ne joueras plus avec ce joueur."),
                            chat::YELLOW,
                        );
                    }
                }
                // (v345) `/forwarder invite` : l'invitation, copiée dans le presse-papier et
                // écrite dans le dossier du jeu (elle est longue à recopier du tchat).
                Event::PasseurInvitation(text) => {
                    let path = self.paths.root.join("invitation_passeurs.txt");
                    let saved = std::fs::write(&path, format!("{text}\n")).is_ok();
                    let copied = arboard::Clipboard::new()
                        .and_then(|mut c| c.set_text(text.clone()))
                        .is_ok();
                    if let Some(s) = &mut self.session {
                        s.chat.say(
                            format!(
                                "Invitation de passeurs, valable {} jours{}{}. L'hébergeur la met \
                                 dans sa commande d'installation : installer.sh passeur \
                                 --invitation \"…\".",
                                minelib_net::proto::PASSEUR_INVITE_DAYS,
                                if copied {
                                    ", copiée dans le presse-papier"
                                } else {
                                    ""
                                },
                                if saved {
                                    ", et écrite dans invitation_passeurs.txt (dossier du jeu)"
                                } else {
                                    ""
                                },
                            ),
                            chat::YELLOW,
                        );
                        s.chat.say(text, chat::GREY);
                    }
                }
                Event::ServerAdmin(text) => {
                    if let Some(s) = self.session.as_mut().filter(|_| !text.is_empty()) {
                        // Liste des OP demandée pour ouvrir l'éditeur de lumières : elle
                        // n'arrive qu'aux OP, on ne l'affiche pas.
                        if !(text.starts_with("OP :") && s.light_op_answer(true)) {
                            s.chat.say(text, chat::YELLOW);
                        }
                    }
                }
                // (v349) Mondes endormis oubliés par le relais pour faire de la place : la copie
                // qu'en garde ce PC devient un monde solo, à rouvrir en ligne.
                Event::WorldsForgotten(worlds) => {
                    let relay = self.accounts.relay_hex();
                    let mut kept = Vec::new();
                    for w in worlds {
                        let copy = online_copies::forgotten(
                            &self.paths.root,
                            &self.paths.saves,
                            &relay,
                            w,
                        );
                        log::info!(
                            "monde « {} » oublié par le relais (personne n'y avait joué depuis {} \
                             jours){}",
                            w.name,
                            w.idle_days,
                            if copy.is_some() {
                                " : sa copie est dans les mondes solo"
                            } else {
                                ""
                            }
                        );
                        if copy.is_some() {
                            kept.push(w.name.clone());
                        }
                    }
                    self.refresh_worlds();
                    self.notify(match (worlds.as_slice(), kept.len()) {
                        ([w], 1) => format!(
                            "« {} » : personne n'y avait joué depuis {} jours, le relais l'a \
                             oublié pour faire de la place. Ta copie est dans tes mondes solo \
                             (« Ouvrir en ligne » le relance).",
                            w.name, w.idle_days
                        ),
                        ([w], _) => format!(
                            "« {} » : personne n'y avait joué depuis {} jours, le relais l'a \
                             oublié pour faire de la place.",
                            w.name, w.idle_days
                        ),
                        (all, n) => format!(
                            "{} mondes endormis oubliés par le relais pour faire de la place ; \
                             {n} copies sont dans tes mondes solo (« Ouvrir en ligne » les \
                             relance).",
                            all.len()
                        ),
                    });
                }
                Event::Kicked(reason) => {
                    let world = self.world_key.clone();
                    if self.session.as_ref().is_some_and(|s| s.build.is_some()) {
                        self.leave_world();
                    }
                    // (v325) Monde supprimé par son créateur : sa copie sur ce PC aussi.
                    if let Some((relay, key)) = world.filter(|_| reason.contains("supprimé")) {
                        online_copies::forget(&self.paths.root, &relay, &key);
                    }
                    self.notify(reason);
                }
                // (v311) Suppression du monde : le compte a la double authentification,
                // le relais veut un code (ou celui donné était faux).
                Event::DeleteWorldCode => {
                    if self.session.as_ref().is_some_and(|s| s.build.is_some()) {
                        self.delete_code.clear();
                        self.delete_code_needed = true;
                        self.screen = Screen::DeleteWorld;
                    }
                }
                Event::BanDone(p) => {
                    if let Some(s) = &mut self.session {
                        s.chat.say(
                            format!(
                                "{p} est banni du relais pour triche : compte à vie, \
                                 machines pour 3 mois."
                            ),
                            chat::YELLOW,
                        );
                    }
                }
                Event::Unreported(p) => {
                    if let Some(s) = &mut self.session {
                        s.chat
                            .say(format!("Signalement de {p} annulé."), chat::YELLOW);
                    }
                }
                Event::Friends(list) => {
                    // (v271) L'ami demandé est dans la liste : la demande est partie (il la
                    // verra même s'il n'est pas connecté), ou vous êtes amis.
                    if self
                        .friend_adding
                        .as_ref()
                        .is_some_and(|(_, t)| self.time - t >= 10.0)
                    {
                        self.friend_adding = None;
                    }
                    let asked = self.friend_adding.as_ref().and_then(|(p, _)| {
                        list.iter()
                            .position(|(f, _)| f.eq_ignore_ascii_case(p))
                    });
                    if let Some(i) = asked {
                        self.friend_adding = None;
                        let name = &list[i].0;
                        let pending = self
                            .accounts
                            .friend_places
                            .get(i)
                            .is_none_or(|w| w.kind == minelib_net::proto::FRIEND_PENDING);
                        let t = if pending {
                            format!(
                                "Demande d'ami envoyée à {name} : il la verra dans ses \
                                 demandes, même s'il n'est pas connecté."
                            )
                        } else {
                            format!("{name} et toi êtes amis.")
                        };
                        self.friends_note = Some((t.clone(), self.time));
                        self.friends_suggest = None;
                        if let Some(s) = &mut self.session {
                            s.chat.say(t, chat::YELLOW);
                        }
                    }
                    // (v231) Dans le tchat seulement pour `/amis` (l'écran des amis redemande
                    // la liste toutes les quelques secondes).
                    if let Some(s) = self.session.as_mut().filter(|s| s.friends_said) {
                        s.friends_said = false;
                        let t = if list.is_empty() {
                            "Aucun ami pour l'instant (/ami <pseudo>).".to_string()
                        } else {
                            let places = &self.accounts.friend_places;
                            let names: Vec<String> = list
                                .iter()
                                .enumerate()
                                .map(|(i, (p, on))| {
                                    let pending = places.get(i).is_some_and(|w| {
                                        w.kind == minelib_net::proto::FRIEND_PENDING
                                    });
                                    let elsewhere = self
                                        .accounts
                                        .friend_elsewhere
                                        .get(i)
                                        .copied()
                                        .unwrap_or(false);
                                    if pending && elsewhere {
                                        format!("{p} (ami sur un autre relais)")
                                    } else if pending {
                                        format!("{p} (demande envoyée)")
                                    } else if *on {
                                        format!("{p} (en ligne)")
                                    } else {
                                        p.clone()
                                    }
                                })
                                .collect();
                            format!("Amis : {}", names.join(", "))
                        };
                        s.chat.say(t, chat::YELLOW);
                    }
                    // Classement des amis à refaire si la liste a changé (pas pour un
                    // simple changement « en ligne »).
                    let names: Vec<String> = list.iter().map(|f| f.0.clone()).collect();
                    if self.screen == Screen::FpsHome && names != self.friend_names {
                        self.friend_names = names;
                        if !self.fps_home.world_tab {
                            self.accounts.room(Cmd::Leaderboard { friends: true });
                        }
                    }
                }
                Event::RoomClosed => {
                    let online = self
                        .session
                        .as_ref()
                        .is_some_and(|s| s.online_match() || s.build.is_some());
                    if online {
                        self.leave_world();
                        self.notify("L'hôte a fermé la partie.".to_string());
                    } else if self.session.is_none() && self.pending_build.take().is_some() {
                        // (v445) Fermé pendant qu'on téléchargeait sa carte.
                        self.current_room = None;
                        self.join_failed("Le monde s'est fermé avant que tu y entres.");
                    }
                }
                // Monde en pause : son relais n'entend plus assez de gardiens (rien n'y change,
                // les modifications du joueur attendent) ; ou il repart.
                Event::Paused(p) => {
                    let p = *p;
                    if let Some(s) = &mut self.session {
                        if let Some(b) = &mut s.build {
                            if b.set_paused(p) {
                                let (m, c) = if p {
                                    (
                                        "Monde en pause : son relais ne joint plus ses gardiens. \
                                         Reprise en cours…",
                                        chat::YELLOW,
                                    )
                                } else {
                                    ("Le monde repart.", chat::YELLOW)
                                };
                                s.chat.say(m.to_string(), c);
                            }
                        }
                    }
                }
                // (v146) Veille : la connexion au relais du monde est fermée ; la connexion de
                // garant aussi (sauf si elle tient un relais), elle reviendra avec nous.
                Event::Dozed { .. } => {
                    if let Some(b) = self.session.as_mut().and_then(|s| s.build.as_mut()) {
                        b.set_dozing();
                    }
                    // (Celle prêtée à son pays reste : elle ne passe pas par le relais du monde.)
                    if !self.garant_pays
                        && !self.garant_worker.as_ref().is_some_and(|w| w.hosting())
                    {
                        self.garant_worker = None;
                        self.garant_worker_tried = false;
                    }
                }
                // (v146) De retour au relais du monde (le même) : la partie continue telle
                // quelle, par la nouvelle connexion.
                Event::TakenOver { .. }
                    if self
                        .session
                        .as_ref()
                        .and_then(|s| s.build.as_ref())
                        .is_some_and(|b| b.is_dozing()) =>
                {
                    if let (Some(b), Some(link)) = (
                        self.session.as_mut().and_then(|s| s.build.as_mut()),
                        self.accounts.link.clone(),
                    ) {
                        b.woke(link);
                    }
                }
                // Le relais du monde est tombé, son relais de secours a repris le monde : la
                // partie continue, par la nouvelle connexion.
                Event::TakenOver { host, .. } => {
                    // La connexion de garant suit le monde chez son nouveau relais (sauf si
                    // c'est elle qui le tient, ou si elle est prêtée à son pays) : il pourra s'y
                    // choisir un relais de secours.
                    if !self.garant_pays
                        && !self.garant_worker.as_ref().is_some_and(|w| w.hosting())
                    {
                        self.garant_worker = None;
                        self.garant_worker_tried = false;
                    }
                    let me = self.accounts.pseudo();
                    let link = self.accounts.link.clone();
                    if let (Some(s), Some(link)) = (&mut self.session, link) {
                        if let Some(b) = &mut s.build {
                            b.set_link(link.clone());
                            if host.eq_ignore_ascii_case(&me) {
                                b.set_owner();
                            } else {
                                b.clear_owner();
                            }
                            s.voice = Some(voice::Voice::new(link));
                            s.chat.say(
                                "Monde repris par son relais de secours : la partie continue."
                                    .to_string(),
                                chat::YELLOW,
                            );
                        }
                    }
                }
                Event::Error(m) => {
                    if self.searching.take().is_some() || self.screen == Screen::FpsHome {
                        self.fps_status = Some(m.clone());
                    }
                    // (v445) Le monde qu'on rejoignait ne s'ouvre pas : l'écran de chargement
                    // s'en va, et on dit pourquoi.
                    if self.session.is_none() && self.joining.is_some() {
                        self.join_failed(m.clone());
                    }
                    // (v271) Réponse à un ami demandé (« Joueur « 1side » inconnu. Voulais-tu
                    // dire « lside »… ») : dans le panneau des amis, avec un bouton pour le
                    // pseudo proposé, et dans le tchat même hors d'un monde en ligne.
                    let adding = self
                        .friend_adding
                        .take()
                        .is_some_and(|(_, t)| self.time - t < 10.0);
                    if adding {
                        self.friends_note = Some((m.clone(), self.time));
                        self.friends_suggest =
                            minelib_net::proto::suggested_player(&m).map(str::to_string);
                    }
                    // (v340) Refus d'une certification (`/fps certif`) : dit aussi en solo.
                    let certif = self
                        .certif_asked
                        .take()
                        .is_some_and(|t| self.time - t < 10.0);
                    // (v340) Envoi refusé d'une carte de « Ajouter une carte » : plus attendu.
                    self.map_adding = None;
                    if let Some(s) = &mut self.session {
                        // Refus de la liste des OP demandée pour l'éditeur de lumières : son
                        // propre message à la place.
                        let editor = m.contains("Réservé aux OP") && s.light_op_answer(false);
                        if !editor && (adding || certif || s.net.is_some() || s.build.is_some()) {
                            s.chat.say(m.clone(), chat::RED);
                        }
                    }
                }
                _ => {
                    if let Some(s) = &mut self.session {
                        s.net_event(&e);
                    }
                }
            }
        }
        if let Some(s) = &mut self.session {
            // (v340) Compte connecté après l'ouverture du monde (connexion automatique plus
            // lente que le monde) : la partie le connaît aussi (`/fps certif`…).
            if s.pseudo.is_empty() && self.accounts.logged_in() {
                s.pseudo = self.accounts.pseudo();
            }
            if let Some(started) = s.room_started.take() {
                self.accounts.room(Cmd::RoomStarted(started));
            }
            if let Some(paused) = s.room_paused.take() {
                self.accounts.room(Cmd::RoomPaused(paused));
            }
            // Résultat de la partie : chaque joueur l'envoie, le relais les compare.
            if let Some(summary) = s.match_result.take() {
                self.accounts
                    .room(Cmd::MatchResult(minelib_net::game::encode(&summary)));
            }
            // (v357) `/fps certif` seule : bascule, d'après la liste des cartes du relais (pas
            // dans la liste, ou liste pas encore reçue : certifiée).
            if let Some(sig) = s.certif_bascule.take() {
                let on = !self
                    .accounts
                    .maps
                    .iter()
                    .any(|m| m.sig == sig && m.certified);
                let cmd = s.certify_cmd(sig, on);
                s.relay_cmds.push(cmd);
            }
            for cmd in std::mem::take(&mut s.relay_cmds) {
                // (v340) `/fps certif` : sa réponse aussi est dite (tchat), même en solo.
                // (Propriétaire) Aussi par son acte.
                if matches!(
                    cmd,
                    Cmd::MapCertify { .. }
                        | Cmd::Owner {
                            act: minelib_net::client::OwnerCmd::Certify { .. },
                            ..
                        }
                ) {
                    self.certif_asked = Some(self.time);
                }
                // (v271) `/ami <pseudo>` : sa réponse aussi est dite (tchat et panneau).
                if let Cmd::Friend { pseudo, add: true } = &cmd {
                    if !pseudo.is_empty() {
                        self.friend_adding = Some((pseudo.clone(), self.time));
                        self.friends_suggest = None;
                    }
                }
                self.accounts.room(cmd);
            }
            if std::mem::take(&mut s.voice_dirty) {
                save_volumes(&self.paths.root.join("voice.txt"), &s.voice_volumes);
            }
        }
        // Exclu par les règles (trois coéquipiers tués) : on quitte la partie.
        if let Some(reason) = self.session.as_mut().and_then(|s| s.kicked.take()) {
            self.leave_world();
            self.notify(reason);
        }
    }

    /// (v466) Les mondes publics repris par le relais de secours de ce jeu, qui s'est arrêté
    /// sans les confier à un autre : au relais de ce PC, qui en pose la suite au dépôt.
    fn adopt_repris(&mut self) {
        for r in garant_worker::take_repris() {
            self.accounts.adopt_taken(r);
        }
        // (v470) Le bail des mondes que le relais de secours de ce jeu sert, tenu par le relais
        // de ce PC.
        for (home, world, on) in garant_worker::take_tenus() {
            self.accounts.hold_for_standby(home, &world, on);
        }
    }

    /// Garant indépendant : simulation, disponibilité annoncée au relais.
    fn garant_update(&mut self, dt: f32) {
        self.adopt_repris();
        // (v466) Le jeu se ferme : son fil de garant est déjà arrêté (`request_quit`) ; il n'en
        // relance pas.
        let closing = self.closing.is_some();
        let free = self.session.is_none()
            && self.accounts.logged_in()
            && self.searching.is_none()
            && self.options.garant;
        self.announce_garant(free);
        // En pleine partie FPS en ligne (ou sur un serveur de construction) : une deuxième
        // connexion peut servir de garant à d'autres joueurs (le relais la préfère quand la
        // partie vient de commencer ; les mondes de construction prennent leurs garants
        // parmi les joueurs d'autres mondes).
        let playing = self.options.garant
            && self.accounts.logged_in()
            && self.session.as_ref().is_some_and(|s| {
                (s.online_match() && s.game.mode == save::GameMode::Fps) || s.build.is_some()
            });
        // (v146) En veille, pas de connexion de garant au relais du monde (elle a été fermée
        // avec la nôtre, sauf si elle tenait un relais). (v147) Si son pays appelle ce joueur,
        // elle va chez lui : il choisit lui-même les hôtes de ses provinces.
        if playing && self.accounts.dozing() {
            if self.garant_worker.as_ref().is_some_and(|w| !w.alive()) {
                self.garant_worker = None;
                self.garant_pays = false;
                self.garant_retry = Some(std::time::Instant::now() + Duration::from_secs(30));
            }
            let now = std::time::Instant::now();
            let me = self.accounts.pseudo();
            let call = self
                .session
                .as_ref()
                .and_then(|s| s.build.as_ref())
                .and_then(|b| b.garant_call().cloned())
                .filter(|c| c.picks(&me));
            let target = call
                .as_ref()
                .map(|c| (c.at.province, c.at.size, c.at.epoch));
            // (v148) Appelé par un autre pays (plus bas, ou repris par son relais de secours) :
            // la connexion de garant y va, si elle ne tient rien.
            if self.garant_pays
                && target.is_some()
                && target != self.garant_target
                && self
                    .garant_worker
                    .as_ref()
                    .is_some_and(|w| !w.busy() && !w.hosting())
            {
                self.garant_worker = None;
                self.garant_pays = false;
            }
            if self.garant_worker.is_none() && !closing && self.garant_retry.is_none_or(|t| now >= t) {
                if let Some(login) = call.and_then(|c| self.accounts.pays_garant_login(&c)) {
                    let maps = self
                        .map_rows
                        .iter()
                        .filter_map(|m| Some((m.sig, m.local.clone()?)))
                        .collect();
                    log::info!("garant en jeu : appelé par son pays, on lui prête notre connexion");
                    self.garant_worker = Some(garant_worker::GarantWorker::start(
                        login,
                        maps,
                        self.paths.root.join("maps"),
                    ));
                    self.garant_pays = true;
                    self.garant_target = target;
                }
            }
            self.garant_worker_tried = false;
            return;
        }
        if playing {
            if self.garant_worker.is_none() && !self.garant_worker_tried && !closing {
                self.garant_worker_tried = true;
                if let Some(login) = self.accounts.garant_login() {
                    let maps = self
                        .map_rows
                        .iter()
                        .filter_map(|m| Some((m.sig, m.local.clone()?)))
                        .collect();
                    self.garant_worker = Some(garant_worker::GarantWorker::start(
                        login,
                        maps,
                        self.paths.root.join("maps"),
                    ));
                    self.garant_pays = false;
                }
            }
            if self.garant_worker.as_ref().is_some_and(|w| !w.alive()) {
                self.garant_worker = None;
                self.garant_pays = false;
            }
        } else {
            // Partie finie (ou quittée) : la partie servie passe au garant en attente.
            self.garant_worker = None;
            self.garant_worker_tried = false;
            self.garant_pays = false;
        }
        if self.session.is_some() {
            return;
        }
        if let Some(g) = &mut self.garant {
            for cmd in g.update(dt) {
                self.accounts.room(cmd);
            }
            // Arbitre : verdict rendu, il redevient libre.
            if g.done {
                self.garant = None;
            }
        }
    }

    /// (v446) Relance la recherche d'une partie sur la carte qu'on cherchait (file commune :
    /// après une partie d'un autre relais qui ne nous a pas pris).
    fn search_again(&mut self) {
        use minelib_net::client::Cmd;
        let Some((sig, name, Some(dir))) = self.searching.clone() else {
            return;
        };
        let players = fpsmap::load(&dir).players();
        self.fps_status = Some("Recherche d'une partie…".into());
        self.accounts.room(Cmd::Search {
            map_sig: sig,
            map: name,
            players,
        });
    }

    fn announce_garant(&mut self, on: bool) {
        if self.garant_announced != Some(on) && self.accounts.logged_in() {
            self.garant_announced = Some(on);
            self.accounts
                .room(minelib_net::client::Cmd::GarantAvailable(on));
        }
    }

    /// Dossier d'une carte de ce PC, par sa signature.
    fn local_map(&mut self, sig: &[u8; 32]) -> Option<PathBuf> {
        if let Some(d) = self
            .map_rows
            .iter()
            .find(|m| m.sig == *sig)
            .and_then(|m| m.local.clone())
        {
            return Some(d);
        }
        let dir = fpsmap::downloaded_dir(&self.paths.root.join("maps"), sig);
        if dir.join("level.txt").exists() {
            return Some(dir);
        }
        let worlds = self.local_worlds();
        worlds
            .into_iter()
            .map(|(d, _)| d)
            .find(|d| self.sig_cache.signature(d).as_ref() == Some(sig))
    }

    /// Mondes de ce PC utilisables comme cartes : `saves` et cartes téléchargées.
    fn local_worlds(&self) -> Vec<(PathBuf, String)> {
        let mut v: Vec<(PathBuf, String)> = save::list_worlds(&self.paths.saves)
            .into_iter()
            .filter(|w| !w.minecraft)
            .map(|w| (w.dir, w.meta.name))
            .collect();
        v.extend(
            save::list_worlds(&self.paths.root.join("maps"))
                .into_iter()
                .map(|w| (w.dir, w.meta.name)),
        );
        v
    }

    /// (v232) Solo → Cartes FPS, liste à jour.
    fn open_solo_maps(&mut self) {
        if self.accounts.logged_in() {
            self.accounts.room(minelib_net::client::Cmd::Maps);
        }
        if self.solo_map_pending.is_none() {
            self.fps_status = None;
        }
        self.solo_maps.polled = self.time;
        self.solo_maps_seen = self.accounts.maps_rev;
        self.refresh_solo_rows();
        self.screen = Screen::SoloMaps;
    }

    /// (v232) Lignes de Solo → Cartes FPS : les cartes du relais, celles téléchargées, et
    /// celles de ses mondes dont les départs sont réglés (index dans `map_rows`).
    fn refresh_solo_rows(&mut self) {
        self.rebuild_map_rows();
        let saves = &self.paths.saves;
        let copies = fpsmap::solo_copies(saves);
        let mut idx = Vec::new();
        let mut rows = Vec::new();
        for (i, m) in self.map_rows.iter().enumerate() {
            let in_saves = m.local.as_ref().is_some_and(|d| d.starts_with(saves));
            if in_saves && !m.configured {
                continue;
            }
            let downloaded = m.local.is_some() && !in_saves;
            let copied = !in_saves && copies.contains(&m.sig);
            idx.push(i);
            rows.push(solo_maps::SoloRow {
                name: m.name.clone(),
                detail: solo_maps::detail(
                    in_saves || copied,
                    downloaded,
                    m.stored,
                    &m.author,
                    m.configured,
                    m.plays,
                ),
                players: m.players,
                can_play: m.local.is_some() || copied || m.stored,
                can_download: !in_saves && !copied && (m.local.is_some() || m.stored),
            });
        }
        self.solo_rows = (idx, rows);
    }

    fn solo_maps_screen(&mut self, input: &Input, size: (u32, u32)) {
        use minelib_net::client::Cmd;
        if self.accounts.maps_rev != self.solo_maps_seen {
            self.solo_maps_seen = self.accounts.maps_rev;
            self.refresh_solo_rows();
        }
        let time = self.time;
        let logged = self.accounts.logged_in();
        let busy = self.solo_map_pending.is_some();
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let action = solo_maps::screen(
            &mut c,
            input,
            &mut self.solo_maps,
            &self.solo_rows.1,
            self.fps_status.as_deref(),
            logged,
            busy,
            time,
        );
        match action {
            solo_maps::SoloMapsAction::None => {}
            solo_maps::SoloMapsAction::Back => {
                self.refresh_worlds();
                self.screen = Screen::Solo;
            }
            solo_maps::SoloMapsAction::Poll => self.accounts.room(Cmd::Maps),
            solo_maps::SoloMapsAction::Refresh => {
                self.sig_cache = fpsmap::SigCache::default();
                self.open_solo_maps();
            }
            solo_maps::SoloMapsAction::Play(k) => {
                if let Some(&i) = self.solo_rows.0.get(k) {
                    self.solo_map_go(i, true);
                }
            }
            solo_maps::SoloMapsAction::Download(k) => {
                if let Some(&i) = self.solo_rows.0.get(k) {
                    self.solo_map_go(i, false);
                }
            }
        }
    }

    /// (v232) Carte `i` de `map_rows` : jouée contre des bots (`play`) ou copiée dans ses
    /// mondes. Du relais : téléchargée d'abord (suite dans `Event::MapDownloaded`).
    fn solo_map_go(&mut self, i: usize, play: bool) {
        use minelib_net::client::Cmd;
        let Some(m) = self.map_rows.get(i).cloned() else {
            return;
        };
        let saves = self.paths.saves.clone();
        let mine = m
            .local
            .clone()
            .filter(|d| d.starts_with(&saves))
            .or_else(|| fpsmap::solo_copy(&saves, &m.sig));
        if let Some(dir) = mine {
            if play {
                self.play_vs_bots(dir);
            } else {
                self.fps_status = Some(format!("« {} » est déjà dans tes mondes.", m.name));
            }
            return;
        }
        if let Some(src) = &m.local {
            self.solo_map_copied(src, &m.name, &m.sig, play);
            return;
        }
        if !self.accounts.logged_in() {
            self.fps_status = Some("Connecte-toi pour télécharger les cartes du relais.".into());
            return;
        }
        if !m.stored {
            self.fps_status = Some("Cette carte est encore en cours d'envoi au relais.".into());
            return;
        }
        self.solo_map_pending = Some((m.sig, m.name.clone(), play));
        self.fps_status = Some("Téléchargement de la carte…".into());
        self.accounts.room(Cmd::DownloadMap(m.sig));
    }

    /// (v232) Carte téléchargée (`src`, dans `maps`) : copiée dans ses mondes, puis jouée
    /// contre des bots (`play`).
    fn solo_map_copied(&mut self, src: &std::path::Path, name: &str, sig: &[u8; 32], play: bool) {
        match fpsmap::copy_to_saves(src, &self.paths.saves, name, sig) {
            Ok(dir) => {
                log::info!("carte copiée dans {}", dir.display());
                self.refresh_worlds();
                self.refresh_solo_rows();
                if play {
                    self.play_vs_bots(dir);
                } else {
                    self.fps_status = Some(format!("« {name} » est maintenant dans tes mondes."));
                }
            }
            Err(e) => self.fps_status = Some(format!("Copie impossible : {e:#}")),
        }
    }

    /// (v232) Ouvre ce monde en mode FPS : partie contre des bots. Un monde qui n'était pas
    /// en mode FPS garde le sien dans son fichier.
    fn play_vs_bots(&mut self, dir: PathBuf) {
        // (v370) Le mode FPS : 12 ans et plus (`parental`).
        if !parental::fps() {
            self.notify(parental::refus("Le mode FPS", parental::Palier::Douze));
            return;
        }
        self.fps_status = None;
        // (v322) En solo : compté depuis près du joueur, la partie contre les bots se place
        // d'elle-même près des départs de la carte (`Session::solo_fps_far`).
        self.play_with(dir, true);
        if let Some(s) = &mut self.session {
            if s.game.mode != save::GameMode::Fps {
                s.saved_mode = Some(s.game.mode);
                s.set_mode(save::GameMode::Fps);
            }
        }
    }

    /// Écran FPS : classement et cartes à jour.
    fn open_fps_home(&mut self) {
        use minelib_net::client::Cmd;
        // (v370) Le mode FPS : 12 ans et plus (`parental`).
        if !parental::fps() {
            self.notify(parental::refus("Le mode FPS", parental::Palier::Douze));
            return;
        }
        self.fps_status = None;
        self.searching = None;
        self.accounts.room(Cmd::Maps);
        self.accounts.room(Cmd::Leaderboard {
            friends: !self.fps_home.world_tab,
        });
        // (v340) Le format choisi la dernière fois (« Équipe »).
        self.fps_home.team = multiplayer::team_or_default(self.options.fps_team);
        self.fps_home.team_open = false;
        self.fps_home.adding = false;
        self.rebuild_map_rows();
        self.screen = Screen::FpsHome;
    }

    /// Cartes de ce PC et du relais, chacune une seule fois (signature).
    fn rebuild_map_rows(&mut self) {
        let mut rows: Vec<multiplayer::MapRow> = Vec::new();
        for (dir, name) in self.local_worlds() {
            let Some(sig) = self.sig_cache.signature(&dir) else {
                continue;
            };
            if rows.iter().any(|r| r.sig == sig) {
                continue;
            }
            let fps = fpsmap::load(&dir);
            rows.push(multiplayer::MapRow {
                sig,
                name,
                author: self.accounts.pseudo(),
                local: Some(dir),
                waiting: 0,
                plays: 0,
                configured: fps.ct.is_some() && fps.t.is_some(),
                players: fps.players(),
                stored: true,
                certified: false,
            });
        }
        for m in &self.accounts.maps {
            match rows.iter_mut().find(|r| r.sig == m.sig) {
                Some(r) => {
                    r.waiting = m.waiting;
                    r.plays = m.plays;
                    r.author = m.author.clone();
                    r.certified = m.certified;
                }
                // Une carte dont la recherche vient de commencer apparaît tout de suite,
                // même si elle n'est pas encore arrivée entière au relais.
                None => rows.push(multiplayer::MapRow {
                    sig: m.sig,
                    name: m.name.clone(),
                    author: m.author.clone(),
                    local: None,
                    waiting: m.waiting,
                    plays: m.plays,
                    configured: true,
                    players: m.players,
                    stored: m.stored,
                    certified: m.certified,
                }),
            }
        }
        // Anciennes versions d'une carte jamais jouées jusqu'au bout en ligne : retirées.
        multiplayer::hide_old_versions(&mut rows);
        // (v340) Les certifiées d'abord, puis les plus jouées.
        multiplayer::sort_rows(&mut rows);
        // La carte choisie reste choisie (les lignes ont pu changer de place).
        let picked = self
            .fps_home
            .selected
            .and_then(|i| self.map_rows.get(i))
            .map(|m| m.sig);
        self.fps_home.selected = picked.and_then(|s| rows.iter().position(|r| r.sig == s));
        self.map_rows = rows;
        if self.fps_home.adding {
            self.rebuild_add_rows();
        }
    }

    /// (v340) Multijoueur → FPS → « Ajouter une carte » : ses mondes (pas les cartes
    /// téléchargées), ceux qu'on peut ajouter d'abord (départs réglés, pas encore dans la
    /// liste FPS du relais), puis ceux qui y sont déjà, puis les autres.
    fn rebuild_add_rows(&mut self) {
        let picked = self
            .fps_home
            .add_selected
            .and_then(|i| self.add_rows.get(i))
            .map(|a| a.sig);
        let mut rows: Vec<multiplayer::AddRow> = Vec::new();
        // (v495) Ajoutée dans le format choisi (« Équipe », en haut à gauche) : « c'est pas
        // parce qu'une carte est déjà en 5v5 que je n'ai pas le droit de l'ajouter en 2v2 »
        // (Viendax). Dans un autre format que le sien, elle y est déjà si le relais a une carte
        // de ce nom, de ce joueur, dans ce format (sa signature exacte n'est faite qu'à l'envoi).
        let players = self.fps_home.team() * 2;
        let me = self.accounts.pseudo();
        for w in save::list_worlds(&self.paths.saves) {
            if w.minecraft {
                continue;
            }
            let Some(sig) = self.sig_cache.signature(&w.dir) else {
                continue;
            };
            let fps = fpsmap::load(&w.dir);
            let listed = if fps.players() == players {
                self.accounts.maps.iter().any(|m| m.sig == sig && m.stored)
            } else {
                self.accounts.maps.iter().any(|m| {
                    m.stored
                        && m.players == players
                        && m.name == w.meta.name
                        && m.author.eq_ignore_ascii_case(&me)
                })
            };
            rows.push(multiplayer::AddRow {
                listed,
                configured: fps.ct.is_some() && fps.t.is_some(),
                players: fps.players(),
                dir: w.dir,
                sig,
                name: w.meta.name,
            });
        }
        rows.sort_by(|a, b| {
            let rank = |r: &multiplayer::AddRow| (!r.can_add(), !r.listed);
            rank(a).cmp(&rank(b)).then(a.name.cmp(&b.name))
        });
        self.fps_home.add_selected = picked.and_then(|s| rows.iter().position(|r| r.sig == s));
        self.add_rows = rows;
    }

    /// (v340) Ce monde (de « Ajouter une carte ») part au relais : une carte FPS proposée à
    /// tous, comme une carte lancée une fois en ligne (et renvoyée par ce PC si le relais
    /// la perd, `maps_upkeep`).
    fn add_map(&mut self, i: usize) {
        use minelib_net::client::Cmd;
        let Some(a) = self.add_rows.get(i).cloned() else {
            return;
        };
        if !self.accounts.logged_in() {
            self.fps_status = Some("Connecte-toi pour ajouter une carte.".into());
            return;
        }
        match fpsmap::package(&a.dir) {
            Ok(mut p) if p.signature() == a.sig => {
                // CHANGEMENT DE CARTE (v495) : ajoutée dans le format choisi (« Équipe »),
                // même si le monde est réglé pour un autre : la carte envoyée porte ce nombre de
                // joueurs (une autre signature : une carte à part dans la liste de ce format).
                // Dans le format du monde, la même carte qu'avant.
                let team = self.fps_home.team();
                if p.fps.players() != team * 2 {
                    p.fps.set_players(team * 2);
                }
                let sig = p.signature();
                if self.accounts.maps.iter().any(|m| m.sig == sig && m.stored) {
                    self.fps_status = Some(format!(
                        "« {} » est déjà dans la liste FPS en {}.",
                        a.name,
                        multiplayer::team_label(team)
                    ));
                    return;
                }
                self.mark_shared(sig);
                self.map_adding = Some((sig, a.name.clone()));
                self.fps_status = Some(format!(
                    "Envoi de « {} » au relais, en {}…",
                    a.name,
                    multiplayer::team_label(team)
                ));
                self.accounts.room(Cmd::UploadMap {
                    sig,
                    name: a.name,
                    bytes: p.to_bytes(),
                    fps: true,
                });
            }
            Ok(_) => {
                // Le monde a changé depuis la liste : on la refait.
                self.sig_cache = fpsmap::SigCache::default();
                self.rebuild_add_rows();
                self.fps_status = Some(format!("« {} » a changé : choisis-le de nouveau.", a.name));
                self.fps_home.adding = true;
            }
            Err(e) => self.fps_status = Some(format!("Carte illisible : {e:#}")),
        }
    }

    fn fps_home_screen(&mut self, input: &Input, size: (u32, u32)) {
        use minelib_net::client::Cmd;
        // Liste du relais reçue : on refait la liste des cartes.
        let relay_maps = self.accounts.maps_rev;
        if relay_maps != self.fps_home_maps_seen {
            self.fps_home_maps_seen = relay_maps;
            self.rebuild_map_rows();
        }
        let time = self.time;
        let busy = self.searching.is_some();
        let me = self.accounts.pseudo();
        // (v505) La famille avec laquelle on cherche (manette avec manette, clavier-souris avec
        // clavier-souris), dite tant que rien d'autre ne l'est.
        let now = familles::maintenant();
        let famille = self.familles.recherche(self.options.play_style, now);
        let famille_txt = if self.familles.clavier_jusqu_a > now {
            format!(
                "Tu cherches {} (encore {}).",
                familles::avec(famille),
                familles::reste(self.familles.clavier_jusqu_a, now)
            )
        } else {
            format!("Tu cherches {}.", familles::avec(famille))
        };
        let mut c = Ctx::new(&mut self.ui, input, size);
        let lobby = multiplayer::LobbyView {
            me: &me,
            friends: &self.accounts.friends,
            members: &self.accounts.party.1,
            invites: &self.accounts.invites,
            color: self.options.fps_color,
            famille: &famille_txt,
        };
        let action = multiplayer::fps_screen(
            &mut c,
            input,
            &mut self.fps_home,
            self.accounts.leaderboard.as_ref(),
            &self.map_rows,
            &self.add_rows,
            self.fps_status.as_deref(),
            busy,
            time,
            lobby,
        );
        // (v315) Classement mondial entier : la suite arrive quand on défile vers la fin.
        if self.fps_home.world_tab {
            self.accounts.leaderboard_more(self.fps_home.scroll);
        }
        match action {
            multiplayer::FpsAction::Back => {
                self.searching = None;
                self.screen = Screen::Multiplayer;
            }
            multiplayer::FpsAction::Poll => {
                self.accounts.room(Cmd::Maps);
                // Amis en ligne (pour les inviter).
                self.accounts.room(Cmd::Friend {
                    pseudo: String::new(),
                    add: false,
                });
            }
            multiplayer::FpsAction::Color(c) => {
                self.options.fps_color = c;
                let _ = self.options.save(&self.paths.options);
            }
            // (v340) Format choisi : gardé pour la prochaine fois.
            multiplayer::FpsAction::Team(n) => {
                if self.options.fps_team != n {
                    self.options.fps_team = n;
                    let _ = self.options.save(&self.paths.options);
                }
            }
            multiplayer::FpsAction::OpenAdd => {
                self.fps_status = None;
                self.rebuild_add_rows();
                self.accounts.room(Cmd::Maps);
            }
            multiplayer::FpsAction::AddMap(i) => self.add_map(i),
            multiplayer::FpsAction::Party(action, pseudo) => {
                use minelib_net::proto;
                if action == proto::PARTY_ACCEPT || action == proto::PARTY_DECLINE {
                    self.accounts
                        .invites
                        .retain(|p| !p.eq_ignore_ascii_case(&pseudo));
                }
                self.accounts.room(Cmd::Party { action, pseudo });
            }
            multiplayer::FpsAction::Refresh => {
                self.sig_cache = fpsmap::SigCache::default();
                self.open_fps_home();
            }
            multiplayer::FpsAction::Tab(friends) => {
                self.accounts.room(Cmd::Leaderboard { friends });
            }
            multiplayer::FpsAction::AddFriend(p) => {
                self.accounts.room(Cmd::Friend {
                    pseudo: p,
                    add: true,
                });
            }
            // En ligne, on joue dans la dernière version (une partie en cours se finit dans
            // la sienne).
            multiplayer::FpsAction::Search(_)
                if self.updater.available.is_some() && self.updater.hold.is_none() =>
            {
                let v = self.updater.available.as_ref().map_or(0, |r| r.version);
                self.fps_status = Some(format!(
                    "Version {v} disponible : mets le jeu à jour (accueil) pour jouer en ligne."
                ));
            }
            multiplayer::FpsAction::Search(i) => {
                // On va jouer : plus garant (le relais fait reprendre la partie servie).
                self.garant = None;
                if let Some(m) = self.map_rows.get(i).cloned() {
                    self.searching = Some((m.sig, m.name.clone(), m.local.clone()));
                    if m.local.is_some() {
                        self.fps_status = Some("Recherche d'une partie…".into());
                        self.accounts.room(Cmd::Search {
                            map_sig: m.sig,
                            map: m.name,
                            players: m.players,
                        });
                    } else {
                        self.fps_status = Some("Téléchargement de la carte…".into());
                        self.accounts.room(Cmd::DownloadMap(m.sig));
                    }
                }
            }
            multiplayer::FpsAction::None => {}
        }
    }

    /// Skins : le sien envoyé au relais à chaque connexion, celui choisi dans la fenêtre
    /// « Ouvrir » vérifié puis gardé, ceux des autres joueurs demandés au relais.
    fn skin_upkeep(&mut self) {
        use minelib_net::client::Cmd;
        // (v446) File commune : entré en visiteur dans la partie d'un autre relais, qui ne
        // connaît pas notre skin : il lui est envoyé aussi.
        if self.accounts.take_visit_skin() {
            self.skin_sent = false;
        }
        if !self.accounts.logged_in() {
            self.skin_sent = false;
        } else if !self.skin_sent {
            self.skin_sent = true;
            // (v348) Au format compact.
            let png =
                skin::upload(std::fs::read(self.paths.root.join("skin.png")).unwrap_or_default());
            self.accounts.room(Cmd::SkinPut(png));
        }
        if let Some(rx) = &self.skin_pick {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.skin_pick = None;
                    self.use_skin_file(&path);
                }
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.skin_pick = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(s) = &mut self.session {
            // (v146) Son skin, déposé chez chaque province où l'on entre ; en veille, ceux des
            // autres sont demandés aux provinces (le relais du monde n'est plus joint).
            if let Some(b) = s.build.as_mut().filter(|b| !b.has_skin()) {
                b.set_skin(skin::upload(
                    std::fs::read(self.paths.root.join("skin.png")).unwrap_or_default(),
                ));
            }
            // (v157) Têtes de joueurs : leur skin, tenu à jour.
            s.update_head_skins(&self.accounts.pseudo());
            let dozing = self.accounts.dozing();
            // (v344) Quelques-unes par seconde : chacune attend sa réponse sur la connexion
            // du joueur, ses autres commandes (tchat, /tp…) passent entre elles. (v347) Pas
            // plus vite que la connexion ne répond : `SKIN_IN_FLIGHT` demandes sans réponse au
            // plus, et par un serveur relais d'iroh (débit limité par le serveur, 26 novembre
            // à 02:54:56), une seule à la fois, `SKIN_ASKS_SLOW_PER_S` par seconde. Une
            // réponse qui ne vient pas libère sa place au bout de `SKIN_REPLY_WAIT`.
            if self.skin_slow.1.elapsed() >= std::time::Duration::from_secs(1) {
                self.skin_slow = (account::world_link_slow(), std::time::Instant::now());
            }
            let slow = self.skin_slow.0;
            let per_s = if slow {
                SKIN_ASKS_SLOW_PER_S
            } else {
                SKIN_ASKS_PER_S
            };
            self.skin_flight
                .retain(|(_, t)| t.elapsed() < SKIN_REPLY_WAIT);
            let (tokens, at) = &mut self.skin_asks;
            *tokens = (*tokens + at.elapsed().as_secs_f32() * per_s).min(SKIN_ASKS_BURST);
            *at = std::time::Instant::now();
            let paused = self
                .skin_later
                .is_some_and(|t| t.elapsed() < SKIN_LATER_WAIT);
            // (Journal : de quoi savoir s'il faut alléger les skins.)
            let (n_later, since) = self.skin_later_log;
            if n_later > 0 && since.elapsed() >= std::time::Duration::from_secs(30) {
                log::info!(
                    "réseau (skins) : le relais a répondu « plus tard » {n_later} fois en {:.0} s \
                     (il envoie déjà ce qu'il s'est fixé ; redemandés ensuite){}",
                    since.elapsed().as_secs_f32(),
                    if slow {
                        ", lien par les serveurs relais d'iroh"
                    } else {
                        ""
                    }
                );
                self.skin_later_log = (0, std::time::Instant::now());
            }
            let n = if paused {
                0
            } else {
                skin_asks_now(*tokens, self.skin_flight.len(), slow)
            };
            let wanted = s.skins.take_wanted_max(n);
            *tokens -= wanted.len() as f32;
            for p in wanted {
                self.skin_flight
                    .push((p.clone(), std::time::Instant::now()));
                match s.build.as_ref().filter(|_| dozing) {
                    Some(b) => b.ask_skin(&p),
                    None => self.accounts.room(Cmd::SkinGet(p)),
                }
            }
            if let Some(b) = s.build.as_mut() {
                for (p, png) in b.take_skins() {
                    self.skin_flight
                        .retain(|(q, _)| !q.eq_ignore_ascii_case(&p));
                    if s.skins.received(&p, &png) {
                        self.skin_later = Some(std::time::Instant::now());
                        self.skin_later_log.0 += 1;
                    }
                }
            }
        }
    }

    /// (v146) Au fond d'un pays : la connexion au relais du monde se ferme (veille), et se
    /// rouvre quand il le faut ; les messages des OP arrivés pendant ce temps par les
    /// provinces sont traités comme ceux du relais du monde.
    fn doze_upkeep(&mut self) {
        // (v317) Dit au réseau, pour les tunnels : en veille, l'un d'eux qui doit s'ouvrir
        // (une région de plus en vue) demande le retour au relais du monde, seul à pouvoir
        // lui donner une route par des passeurs. (Dit aussi hors d'un monde : la veille
        // finie, plus aucun tunnel n'attend.)
        minelib_net::fast::set_dozing(self.accounts.dozing());
        let Some(b) = self.session.as_mut().and_then(|s| s.build.as_mut()) else {
            return;
        };
        if self.accounts.dozing() {
            if b.wake_needed() || minelib_net::fast::take_route_wanted() {
                self.accounts.wake();
            }
        } else if b.doze_ready() {
            if let Some(room) = b.room() {
                self.accounts.doze(room);
            }
        }
        let notices = b.take_notices();
        self.accounts.game_events.extend(notices);
    }

    /// Carte jouée en partie FPS en ligne : on la gardera disponible pour les autres.
    fn mark_shared(&mut self, sig: [u8; 32]) {
        if self.shared_maps.insert(sig) {
            let text: String = self
                .shared_maps
                .iter()
                .map(|s| format!("{}\n", minelib_net::crypto::hex(s)))
                .collect();
            let path = self.paths.root.join("maps").join("partagees.txt");
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(path, text);
        }
    }

    /// Cartes FPS de ce PC que le relais n'a pas (relais changé, PC-relais éteint) : on
    /// les lui renvoie, une ou deux à la fois. Seulement celles déjà jouées en ligne, et
    /// (v340) celles ajoutées par « Ajouter une carte ».
    fn maps_upkeep(&mut self) {
        use minelib_net::client::Cmd;
        if !self.accounts.logged_in() {
            self.maps_asked = false;
            self.reshared.clear();
            return;
        }
        if !self.maps_asked {
            self.maps_asked = true;
            self.accounts.room(Cmd::Maps);
            return;
        }
        if self.accounts.maps_rev == self.maps_rev_seen {
            return;
        }
        self.maps_rev_seen = self.accounts.maps_rev;
        let missing: Vec<[u8; 32]> = self
            .shared_maps
            .iter()
            .filter(|s| !self.reshared.contains(*s))
            .filter(|s| !self.accounts.maps.iter().any(|m| m.sig == **s && m.stored))
            .copied()
            .take(2)
            .collect();
        for sig in missing {
            self.reshared.insert(sig);
            let Some(dir) = self.local_map(&sig) else {
                continue;
            };
            let Ok(p) = fpsmap::package(&dir) else {
                continue;
            };
            // Le monde a pu changer depuis la partie : seulement s'il est identique.
            if p.signature() != sig {
                continue;
            }
            let name = self
                .local_worlds()
                .into_iter()
                .find(|(d, _)| *d == dir)
                .map_or_else(|| "Carte".into(), |(_, n)| n);
            log::info!(
                "carte {} renvoyée au relais",
                minelib_net::crypto::hex(&sig[..6])
            );
            self.accounts.room(Cmd::UploadMap {
                sig,
                name,
                bytes: p.to_bytes(),
                fps: true,
            });
        }
    }

    /// Prend ce fichier comme skin (vérifié : PNG de 64 × 64 ou 64 × 32).
    fn use_skin_file(&mut self, path: &std::path::Path) {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                self.skin_msg = Some((format!("Lecture impossible : {e}"), false));
                return;
            }
        };
        match skin::Skin::from_png(&bytes) {
            Ok(sk) => {
                if let Err(e) = std::fs::write(self.paths.root.join("skin.png"), &bytes) {
                    self.skin_msg = Some((format!("Enregistrement impossible : {e}"), false));
                    return;
                }
                self.my_skin = Some(sk.clone());
                if let Some(s) = &mut self.session {
                    s.skins.set_mine(Some(sk));
                }
                // Envoyé au relais (les autres le verront).
                self.skin_sent = false;
                self.skin_msg = Some(("Skin changé.".into(), true));
            }
            Err(e) => self.skin_msg = Some((format!("Skin refusé : {e:#}"), false)),
        }
    }

    /// Ouvre la fenêtre « Ouvrir » (Windows) pour choisir un skin, sans bloquer le jeu.
    fn pick_skin(&mut self) {
        #[cfg(windows)]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let file = rfd::FileDialog::new()
                    .set_title("Choisir un skin (PNG 64 × 64)")
                    .add_filter("Skin", &["png"])
                    .pick_file();
                let _ = tx.send(file);
            });
            self.skin_pick = Some(rx);
        }
        #[cfg(not(windows))]
        {
            let path = self.paths.root.join("skin.png");
            self.skin_msg = Some((format!("Dépose ton skin ici : {}", path.display()), true));
            if path.exists() {
                self.use_skin_file(&path);
            }
        }
    }

    /// Ouvre la partie FPS trouvée par la recherche, dont ce jeu est l'hôte (seul en
    /// attendant les autres).
    fn host_world(&mut self, dir: PathBuf, sig: [u8; 32]) {
        if !parental::fps() {
            self.notify(parental::refus("Le mode FPS", parental::Palier::Douze));
            return;
        }
        let Some(link) = self.accounts.link.clone() else {
            self.notify("Connecte-toi d'abord à ton compte.".to_string());
            return;
        };
        self.play_with(dir, false);
        let pseudo = self.accounts.pseudo();
        if let Some(s) = &mut self.session {
            // (v322) Comptée depuis l'origine de la carte (celle de la partie, chez tous).
            let map = s.fps_map();
            s.game.mode = save::GameMode::Fps;
            // Pas de vol en partie en ligne.
            s.game.can_fly = false;
            s.player.flying = false;
            s.voice = Some(voice::Voice::new(link.clone()));
            let mut net = netgame::NetGame::host(link, pseudo, map, sig, s.spawn_pos());
            // Ses amis du lobby le rejoindront dans son équipe.
            net.set_own_party(self.accounts.party.0);
            s.net = Some(net);
            s.chat.say(
                "Aucune partie en attente : tu es dans la tienne. Elle commence à 10 joueurs \
                 (échauffement en attendant).",
                chat::YELLOW,
            );
        }
    }

    /// Partie FPS rejointe : même carte (signature vérifiée par l'hôte).
    fn join_world(&mut self, dir: PathBuf, sig: [u8; 32], host: String) {
        if !parental::fps() {
            self.notify(parental::refus("Le mode FPS", parental::Palier::Douze));
            return;
        }
        let Some(link) = self.accounts.link.clone() else {
            return;
        };
        self.play_with(dir, false);
        if let Some(s) = &mut self.session {
            s.game.mode = save::GameMode::Fps;
            // Pas de vol en partie en ligne.
            s.game.can_fly = false;
            s.player.flying = false;
            s.voice = Some(voice::Voice::new(link.clone()));
            // (v220) Présenté à l'hôte seulement une fois son monde chargé (voir
            // `Session::loading`) : personne ne le voit apparaître avant.
            s.net = Some(netgame::NetGame::guest_loading(link, sig));
            s.chat.say(
                if host.is_empty() {
                    "Partie rejointe.".to_string()
                } else {
                    format!("Partie de {host} rejointe.")
                },
                chat::YELLOW,
            );
        }
    }

    /// Ouvre en ligne le monde solo `solo` (ce jeu en est le propriétaire). (v325) Un
    /// nouveau serveur, joué dans une copie à part (`online_copies`) : le monde solo n'en
    /// sait plus rien, et l'ouvrir de nouveau en ligne fait un autre serveur.
    fn host_build(&mut self, solo: PathBuf) {
        if self.accounts.link.is_none() {
            self.notify("Connecte-toi d'abord à ton compte.".to_string());
            return;
        }
        let name = save::list_worlds(&self.paths.saves)
            .into_iter()
            .find(|w| w.dir == solo)
            .map_or_else(|| "Monde".into(), |w| w.meta.name);
        let dir = match online_copies::fork(&self.paths.root, &solo) {
            Ok(d) => d,
            Err(e) => {
                self.notify(format!("Copie du monde impossible : {e:#}"));
                return;
            }
        };
        self.host_online(dir, true, name, Open::New);
    }

    /// (v445) L'écran de chargement du monde `name`, tout de suite (`Joining`) : sa première
    /// étape, `step`, est en cours.
    fn start_joining(&mut self, name: &str, step: &'static str) {
        self.join_cancelled = false;
        log::info!("rejoindre « {name} » : écran de chargement tout de suite ({step})");
        self.joining = Some(Joining::new(name, step, self.time));
    }

    /// (v445) Une étape du monde qu'on rejoint (rien si on n'en rejoint pas).
    fn join_step(&mut self, step: &'static str, state: impl Into<String>) {
        if let Some(j) = &mut self.joining {
            j.step(step, state);
        }
    }

    /// (v445) Le monde qu'on rejoignait ne s'ouvre pas : retour à l'écran d'avant (la liste),
    /// avec `why` en haut de l'écran.
    fn join_failed(&mut self, why: impl Into<String>) {
        let why = why.into();
        if self.session.is_none() {
            if let Some(j) = self.joining.take() {
                log::info!(
                    "rejoindre « {} » : pas ouvert, {:.1} s après le clic ({why})",
                    j.name,
                    self.time - j.since
                );
            }
        }
        self.notify(why);
    }

    /// (v445) Échap sur l'écran de chargement d'avant la partie : on n'y va plus. Ce qui était
    /// demandé au relais est abandonné ; si le monde s'ouvre quand même, on en repart
    /// (`join_cancelled`, vu à `Event::Joined` et `Event::Hosted`).
    fn cancel_joining(&mut self) {
        let Some(j) = self.joining.take() else {
            return;
        };
        log::info!(
            "rejoindre « {} » : abandonné par le joueur, {:.1} s après le clic",
            j.name,
            self.time - j.since
        );
        self.drop_join();
    }

    /// (v481) Ce qui était demandé pour le monde qu'on rejoignait est abandonné (Échap, ou rien
    /// n'avance : `join_stalled`) : plus de réveil redemandé ; passé sur le relais d'un autre
    /// PC, retour à celui du compte (`Accounts::cancel_world_join`) ; si le monde s'ouvre quand
    /// même, on en repart (`join_cancelled`, vu à `Event::Joined` et `Event::Hosted`).
    fn drop_join(&mut self) {
        self.join_cancelled = true;
        self.accounts.cancel_world_join();
        // Déjà entré dans la partie, sa carte en téléchargement : on en repart.
        if self.pending_build.take().is_some() {
            self.join_cancelled = false;
            self.current_room = None;
            self.accounts.room(minelib_net::client::Cmd::Leave);
        }
    }

    /// (v481) Rien n'a changé sur l'écran de chargement depuis `JOIN_STALL_S` (sans attente qui
    /// ait son propre délai) : le jeu abandonne comme Échap, et dit pourquoi. L'écran ne reste
    /// jamais à attendre sans fin.
    fn join_stalled(&mut self) {
        let Some(j) = self.joining.take() else {
            return;
        };
        log::warn!(
            "rejoindre « {} » : rien n'a avancé depuis {:.0} s ({}) : abandonné, {:.1} s après le clic",
            j.name,
            JOIN_STALL_S,
            j.line(|t| t.to_string()),
            self.time - j.since
        );
        self.drop_join();
        self.notify(format!(
            "« {} » ne répond pas : rien n'a avancé depuis {:.0} secondes. Réessaie dans un moment.",
            j.name, JOIN_STALL_S
        ));
    }

    /// (v445) L'écran de chargement d'un monde qu'on rejoint, avant que sa partie n'existe :
    /// à la place du menu d'où on l'a rejoint. Échap : on n'y va plus.
    /// (v513) Le démarrage sur téléphone (`Startup`) : le fond, le logo et « MINELIB » là où
    /// les dessine l'écran de lancement de l'appli, la barre qui avance (`startup_goal`), puis
    /// le menu quand le jeu est prêt et la barre au bout.
    fn startup_screen(&mut self, size: (u32, u32), bords: [f32; 4], dt: f32) {
        let loaded = self.loaded();
        let Some(st) = self.startup.as_mut() else {
            return;
        };
        // (v526) La barre repart d'où en est celle de l'écran de lancement de l'iPhone (elle a
        // avancé pendant la préparation du rendu) : elle ne recule pas quand le jeu le remplace.
        if st.since == 0.0 && st.fixed.is_none() {
            if let Some(p) = minelib_platform::splash_progress() {
                st.bar = st.bar.max(p);
            }
        }
        let done = st.step(loaded, dt);
        let (bar, since) = (st.bar, st.since);
        let (w, h) = (size.0 as f32, size.1 as f32);
        let p = startup_layout(w, h, toile::densite(), bords);
        let ui = &mut self.ui;
        ui.set_safe([0.0; 4]);
        ui.rect(0.0, 0.0, w, h, srgb_ui(STARTUP_BACK));
        let side = minelib_render::textures::LOGO_SIZE as f32 * p.k;
        ui.image("gui/logo", p.logo.0, p.logo.1, side, side, WHITE);
        let name = "MINELIB";
        let n = name.chars().count();
        let x = ((w - n as f32 * 8.0 * p.name_scale) / 2.0).floor();
        for (i, ch) in name.chars().enumerate() {
            let at = x + i as f32 * 8.0 * p.name_scale;
            ui.text(
                at,
                p.name_y,
                p.name_scale,
                menu::logo_color(i, n),
                ch.to_string(),
            );
        }
        let [tx, ty, tw, th] = p.track;
        ui.rect(tx, ty, tw, th, srgb_ui(STARTUP_TRACK));
        let e = p.edge;
        let (bx, by, bw, bh) = (tx + e, ty + e, tw - 2.0 * e, th - 2.0 * e);
        const N: usize = STARTUP_SEGMENTS;
        for i in 0..N {
            let (a, b) = (i as f32 / N as f32, ((i + 1) as f32 / N as f32).min(bar));
            if b > a {
                ui.rect(bx + bw * a, by, bw * (b - a), bh, menu::logo_color(i, N));
            }
        }
        let ts = p.text_scale;
        let tw_text = Ui::text_width(STARTUP_TEXT, ts);
        ui.text(
            ((w - tw_text) / 2.0).floor(),
            ty - 6.0 * e - 9.0 * ts,
            ts,
            GREY,
            STARTUP_TEXT,
        );
        if done {
            self.startup = None;
            log::info!(
                "démarrage : menu à {:.2} s (écran du démarrage montré {:.2} s)",
                boot_s(),
                since
            );
        }
    }

    fn joining_screen(&mut self, input: &Input, size: (u32, u32)) {
        let code = self.accounts.join_code_asked();
        let mut sous = 0.0;
        if let Some(j) = &self.joining {
            let room = if code.is_some() { JOIN_CODE_ROOM } else { 0.0 };
            sous = world_loading_screen(&mut self.ui, input, size, None, Some(j), self.time, room);
        }
        // (v478) Le relais du PC où est le monde demande le code de double authentification (ce
        // PC n'y est pas encore de confiance) : il se tape ici, et part dès ses 6 chiffres.
        // Avant, rien ne le disait, et le chargement ne finissait jamais.
        if let Some(wrong) = code {
            let mut send = None;
            if let Some(j) = &mut self.joining {
                menu::edit_text(&mut j.code, input, 6);
                j.code.retain(|ch| ch.is_ascii_digit());
                join_code_prompt(&mut self.ui, input, size, sous, &j.code, wrong, self.time);
                if j.code.len() == 6 {
                    send = j.code.parse::<u32>().ok();
                    j.code.clear();
                }
            }
            if let Some(code) = send {
                self.accounts.send_join_code(code);
            }
        }
        if input.pressed(KeyCode::Escape) {
            self.cancel_joining();
        }
        // (v481) Jamais d'attente sans fin : rien qui change pendant `JOIN_STALL_S`, on
        // abandonne et on le dit.
        let waits = self.accounts.join_waits_on_its_own();
        let time = self.time;
        if self.joining.as_mut().is_some_and(|j| j.watch(time, waits)) {
            self.join_stalled();
        }
    }

    /// (v325) Réveille le monde endormi `e` (son entrée dans la liste), joué dans sa copie :
    /// celle que ce PC en garde, sinon (endormi avant la v325) là où il se jouait alors.
    /// (v445) Le réveil demandé, l'écran de chargement est montré tout de suite (`Joining`),
    /// à la place de « Réveil de … » en haut de la liste.
    fn wake_world(&mut self, e: &minelib_net::proto::ServerEntry) {
        if self.accounts.link.is_none() {
            self.notify("Connecte-toi d'abord à ton compte.".to_string());
            return;
        }
        let me = self.accounts.pseudo();
        let creator = e.creator.eq_ignore_ascii_case(&me) || e.host.eq_ignore_ascii_case(&me);
        let keeper = !e.keeper.is_empty() && e.keeper.eq_ignore_ascii_case(&me);
        // (v432) Le relais de ce monde ne répond pas : le nôtre le rouvre depuis sa copie au
        // dépôt (tout joueur qui a le droit d'y entrer).
        if self.accounts.relay_off(e) {
            self.start_joining(&e.name, "Réveil depuis sa copie au dépôt");
            self.accounts.wake_stored(e.relay_key, &e.world, &e.name);
            return;
        }
        if e.elsewhere() {
            // (v427) On passe sur son relais, qui le réveille depuis la copie qu'il en garde.
            if self.accounts.wake_elsewhere(e) {
                self.start_joining(&e.name, "Réveil sur son relais");
            } else if let Some(m) = self.accounts.error_text() {
                self.notify(m);
            }
            return;
        }
        // (v432) Le relais garde aussi ses mondes au dépôt : il les rouvre depuis sa copie,
        // après avoir vérifié qu'ils ne sont pas ouverts ailleurs et pris la version la plus
        // récente (jouée ailleurs pendant son absence). Sa copie à lui ne sert plus qu'à
        // défaut : un second clic, quand le relais n'en a pas.
        if self.accounts.relay_stores_worlds() && !self.accounts.stored_failed(&e.world) {
            self.start_joining(&e.name, "Réveil du monde");
            self.accounts.wake_stored([0; 32], &e.world, &e.name);
            return;
        }
        // (v350) Le relais garde les mondes endormis : tout joueur qui peut y entrer le
        // réveille depuis sa copie, sans copie sur ce PC (il en devient l'hôte, et le jeu
        // télécharge la carte). Celui qui en garde le dernier état et en a la copie ici la
        // prend, comme avant (c'est la même). Son créateur qui n'en a qu'une plus ancienne
        // essaie d'abord celle du relais ; un deuxième clic prend la sienne.
        let mine = keeper
            .then(|| online_copies::find(&self.paths.root, &self.accounts.relay_hex(), &e.world))
            .flatten();
        let again = self
            .wake_confirm
            .as_ref()
            .is_some_and(|(k, t)| *k == e.world && self.time - t < 8.0);
        if self.accounts.relay_keeps_worlds() && mine.is_none() && !again {
            if creator {
                self.wake_confirm = Some((e.world.clone(), self.time));
            }
            log::info!("réveil du monde {} depuis la copie du relais", e.world);
            self.start_joining(&e.name, "Réveil du monde");
            self.accounts
                .room(minelib_net::client::Cmd::WakeKept(e.world.clone()));
            return;
        }
        if !creator && !keeper {
            let who = if e.keeper.is_empty() || e.keeper.eq_ignore_ascii_case(&e.host) {
                e.host.clone()
            } else {
                format!("{} ou {}", e.host, e.keeper)
            };
            self.notify(format!("Ce monde dort : seul {who} peut le réveiller."));
            return;
        }
        // Son créateur, alors qu'un autre en garde le dernier état : sa copie à lui est plus
        // ancienne. Un deuxième clic le confirme.
        if !keeper && !e.keeper.is_empty() {
            let again = self
                .wake_confirm
                .take()
                .is_some_and(|(k, t)| k == e.world && self.time - t < 8.0);
            if !again {
                self.wake_confirm = Some((e.world.clone(), self.time));
                self.notify(format!(
                    "{} garde le dernier état de ce monde. « Jouer » encore : avec ta \
                     copie, plus ancienne.",
                    e.keeper
                ));
                return;
            }
        }
        let root = self.paths.root.clone();
        let relay = self.accounts.relay_hex();
        let found = online_copies::find(&root, &relay, &e.world)
            .or_else(|| online_copies::before_v325(&root, &self.paths.saves, &e.map, creator));
        let Some(src) = found else {
            let who = if keeper { e.host.clone() } else { e.keeper.clone() };
            self.notify(format!(
                "Pas de copie de ce monde sur ce PC : {who} doit le réveiller depuis le sien."
            ));
            return;
        };
        // Sa copie à lui, ou une copie à part de là où il se jouait (jamais le monde solo ni
        // la carte téléchargée eux-mêmes).
        let (dir, fresh) = if online_copies::is_copy(&root, &src) {
            (src, false)
        } else {
            match online_copies::fork(&root, &src) {
                Ok(d) => (d, true),
                Err(err) => {
                    self.notify(format!("Copie du monde impossible : {err:#}"));
                    return;
                }
            }
        };
        log::info!("réveil du monde {} depuis {}", e.world, dir.display());
        self.host_online(
            dir,
            fresh,
            e.map.clone(),
            Open::Wake {
                title: e.name.clone(),
                world: e.world.clone(),
            },
        );
        // (v445) Une copie sans clé de terrain : la partie attend le réveil (`Event::Hosted`).
        if self.session.is_none() && self.hosting.as_ref().is_some_and(|h| h.deferred) {
            self.start_joining(&e.name, "Réveil du monde");
        }
    }

    /// (v325) Propriétaire d'un monde en ligne qui s'en va : sa copie (`dir`) en garde le
    /// dernier état. Jamais ouvert en ligne (le relais n'a pas répondu) : la copie où l'on a
    /// joué devient un monde solo, plutôt que de rester où personne ne la verrait.
    fn keep_online_copy(&mut self, dir: &std::path::Path) {
        let root = self.paths.root.clone();
        match self.world_key.clone() {
            Some((relay, key)) => online_copies::keep(&root, &relay, &key, dir),
            None if online_copies::is_copy(&root, dir) => {
                match online_copies::to_solo(&root, &self.paths.saves, dir) {
                    Ok(d) => log::info!("monde jamais ouvert en ligne : dans les mondes solo ({})", d.display()),
                    Err(e) => log::warn!("copie d'un monde jamais ouvert en ligne : {e:#}"),
                }
            }
            None => {}
        }
    }

    /// (v325) Ouvre en ligne le monde joué dans `dir` (sa copie en ligne ; `fresh` : faite
    /// à l'instant), sous le nom de carte `name` : un nouveau serveur, ou (`how`) le monde
    /// endormi qu'on réveille, ou (v326) un nouveau serveur qui fait place à la limite.
    fn host_online(&mut self, dir: PathBuf, fresh: bool, name: String, how: Open) {
        // (Rien d'ouvert : une copie faite pour cette ouverture ne sert à rien.)
        let drop_fresh = |root: &std::path::Path, dir: &std::path::Path| {
            if fresh && online_copies::is_copy(root, dir) {
                let _ = std::fs::remove_dir_all(dir);
            }
        };
        let Some(link) = self.accounts.link.clone() else {
            drop_fresh(&self.paths.root, &dir);
            self.notify("Connecte-toi d'abord à ton compte.".to_string());
            return;
        };
        let Ok(p) = fpsmap::package(&dir) else {
            drop_fresh(&self.paths.root, &dir);
            self.notify("Monde illisible.".to_string());
            return;
        };
        // (v330) La carte part sans la graine ni la clé de terrain : le relais les garde (il
        // ne donne la clé qu'aux joueurs, et la graine qu'aux OP du serveur).
        let (p, seed, terrain) = fpsmap::without_seed(p, &dir);
        let sig = p.signature();
        self.world_key = None;
        self.wake_confirm = None;
        self.world_terrain = None;
        // (v330) Une copie sans clé de terrain (gardée par un invité devenu propriétaire) : la
        // partie ne s'ouvre qu'une fois le monde réveillé, avec la clé du relais
        // (`Event::Hosted`).
        let deferred = terrain == 0 && matches!(how, Open::Wake { .. });
        if !deferred {
            self.play_with(dir.clone(), true);
            if self.session.is_none() {
                // (Monde illisible : rien n'est ouvert en ligne.)
                drop_fresh(&self.paths.root, &dir);
                return;
            }
        } else {
            // (Ce que `play_with` fait d'abord : plus garant, avant d'entrer dans le monde.)
            if self.garant.take().is_some() {
                self.accounts.room(minelib_net::client::Cmd::Leave);
            }
            self.announce_garant(false);
            self.session = None;
            self.clear_meshes = true;
        }
        self.hosting = Some(Hosting {
            dir,
            fresh,
            upload: (sig, name.clone(), p.to_bytes()),
            replaced: match &how {
                Open::Replacing { world, .. } => Some(world.clone()),
                _ => None,
            },
            deferred,
        });
        let pseudo = self.accounts.pseudo();
        if !deferred {
            self.attach_host_net(link);
        }
        self.accounts.room(match how {
            Open::Wake { title, world } => minelib_net::client::Cmd::WakeWorld {
                name: title,
                map: name.clone(),
                map_sig: sig,
                world,
                seed,
                terrain,
            },
            Open::New => minelib_net::client::Cmd::Host {
                kind: 1,
                name: format!("{name} ({pseudo})"),
                map: name.clone(),
                map_sig: sig,
                max_players: 0,
                seed,
                terrain,
            },
            Open::Replacing { world, code } => minelib_net::client::Cmd::HostReplacing {
                name: format!("{name} ({pseudo})"),
                map: name.clone(),
                map_sig: sig,
                replace: world,
                code,
                seed,
                terrain,
            },
        });
        // (v229) La météo du serveur, et le monde (pour ceux qui le rejoignent, pas pour la
        // liste des cartes) : une fois ouvert (`Event::Hosted`).
    }

    /// (v325) La partie ouverte (ou réveillée) en ligne dont on est l'hôte : son mode, la voix
    /// et le réseau du monde de construction.
    fn attach_host_net(&mut self, link: std::sync::mpsc::Sender<minelib_net::transport::Inbound>) {
        let pseudo = self.accounts.pseudo();
        if let Some(s) = &mut self.session {
            if s.game.mode == save::GameMode::Fps {
                s.game.mode = save::GameMode::Creative;
            }
            s.voice = Some(voice::Voice::new(link.clone()));
            let mut b = buildnet::BuildNet::new(link, pseudo, true);
            b.set_node_dir(self.accounts.relay_dir());
            b.set_identity(self.accounts.identity.clone());
            // (v318) La partie compte depuis cette origine (loin du centre, proche du joueur).
            b.set_origin(s.world.origin_blocks());
            s.build = Some(b);
        }
    }

    /// Monde de construction rejoint.
    fn join_build(&mut self, dir: PathBuf, host: String) {
        let Some(link) = self.accounts.link.clone() else {
            self.join_failed("Connecte-toi d'abord à ton compte.");
            return;
        };
        // Jamais dans un monde solo de ce PC (même identique) : le serveur a sa copie à
        // part, et ce qu'on y fait ne touche pas au monde solo (ni l'inverse).
        let maps = self.paths.root.join("maps");
        let dir = if dir.starts_with(&maps) {
            dir
        } else {
            let name = save::list_worlds(&self.paths.saves)
                .into_iter()
                .find(|w| w.dir == dir)
                .map_or_else(|| "Monde".into(), |w| w.meta.name);
            match fpsmap::package(&dir).and_then(|p| fpsmap::unpack(&maps, &name, &p.to_bytes())) {
                Ok(d) => d,
                Err(e) => {
                    log::warn!("copie du monde du serveur : {e:#}");
                    self.join_failed(format!("Copie du monde impossible : {e:#}"));
                    return;
                }
            }
        };
        // (v442) Ses écrans vidéo sont à lui, pas dans la copie du relais : ceux de la copie en
        // ligne de ce monde sur ce PC (`en_ligne/…`) le suivent dans la carte où il le rejoue
        // maintenant, réveillé par le relais (depuis la v432), la première fois.
        if let Some((relay, key)) = &self.world_key {
            if let Some(src) = online_copies::find(&self.paths.root, relay, key) {
                if let Some(n) = screen::carry_over(&src, &dir) {
                    log::info!(
                        "écrans vidéo : {n} repris de la copie en ligne de ce monde ({})",
                        src.display()
                    );
                }
            }
        }
        // (v330) La clé de terrain que le relais vient de donner (pas dans la carte).
        self.play_with_terrain(dir, true, self.world_terrain);
        let pseudo = self.accounts.pseudo();
        if let Some(s) = &mut self.session {
            s.game.mode = save::GameMode::Creative;
            s.voice = Some(voice::Voice::new(link.clone()));
            let mut b = buildnet::BuildNet::new(link, pseudo, false);
            b.set_node_dir(self.accounts.relay_dir());
            b.set_identity(self.accounts.identity.clone());
            // (v318) La partie compte depuis cette origine (loin du centre, proche du joueur).
            b.set_origin(s.world.origin_blocks());
            s.build = Some(b);
            s.chat
                .say(format!("Monde de {host} rejoint."), chat::YELLOW);
        }
        // Mode de jeu par défaut du serveur (si l'on n'en est pas OP).
        self.accounts.room(minelib_net::client::Cmd::ServerAdmin {
            action: minelib_net::proto::SERVER_GAMEMODE_QUERY,
            pseudo: String::new(),
            reason: String::new(),
        });
        // (v328) Sa graine : verrouillée ou non, et ce qui vaut pour nous.
        self.accounts.room(minelib_net::client::Cmd::ServerAdmin {
            action: minelib_net::proto::SERVER_SEED,
            pseudo: String::new(),
            reason: String::new(),
        });
    }

    /// Réponses du relais, et options à enregistrer (clé du relais, dernier pseudo).
    fn poll_accounts(&mut self) {
        let relayed = self
            .session
            .as_mut()
            .and_then(|s| s.build.as_mut())
            .is_some_and(|b| b.take_relayed_beat());
        if relayed {
            self.accounts.relayed_beat();
        }
        // (v449) Équité : la partie servie par ce PC sait quels joueurs lui sont joints par
        // une liaison directe ami par ami.
        if let Some(n) = self.session.as_mut().and_then(|s| s.net.as_mut()) {
            n.set_direct_guests(self.accounts.direct_guests());
            // (v452) La vraie limite des serveurs relais d'iroh : ce que ce PC envoie par eux,
            // et à qui (rien si la partie n'est pas servie par ce PC).
            // (v497) Et ce que ce serveur relais laisse passer à ce PC, appris en jouant
            // (avant la mesure : c'est elle qui refait le plan).
            n.set_iroh_limit(self.accounts.iroh_limit());
            let (stamp, load) = self.accounts.iroh_load();
            n.set_iroh_load(stamp, load);
        }
        // (v320) Au menu, sans partie : le lien avec le relais peut changer de connexion
        // (par des passeurs). Changé, ce qu'on avait dit à l'ancienne est redit.
        self.accounts.set_idle(
            self.session.is_none()
                && self.searching.is_none()
                && self.garant.is_none()
                && self.garant_worker.is_none(),
        );
        // (v481) Un monde qui se lit, se télécharge ou s'ouvre : le compte ne change pas de
        // relais pendant ce temps (au menu sans rien en cours, il revient sur le sien).
        self.accounts.set_loading(
            self.joining.is_some() || self.pending_build.is_some() || self.solo_map_pending.is_some(),
        );
        self.accounts.poll();
        // (v432) Un monde qui se lit chez les gardiens du dépôt : où on en est. (v445) Sur
        // l'écran de chargement, s'il est montré.
        if let Some(n) = self.accounts.take_fetch_note() {
            match self.accounts.fetch_progress() {
                Some((done, total)) if self.joining.is_some() => {
                    self.join_step("Copie lue chez les gardiens du dépôt", format!("{done}/{total}"));
                }
                _ => self.notify(n),
            }
        }
        // (v478) Rejoindre un monde ouvert sur le PC d'un ami : sur l'écran de chargement, le
        // monde cherché sur son relais, puis le passage sur ce relais et le code de double
        // authentification qu'il demande.
        for note in self.accounts.take_join_notes() {
            let Some(j) = &mut self.joining else {
                continue;
            };
            match note {
                account::JoinNote::Seeking => j.turn(STEP_OPEN_ELSEWHERE, STEP_SEEK),
                account::JoinNote::Found => j.step("Connexion à son relais", STEP_RUNNING),
                account::JoinNote::CodeAsked { wrong } => {
                    j.code.clear();
                    j.now(if wrong { STEP_CODE_WRONG } else { STEP_CODE_ASKED });
                }
                account::JoinNote::CodeSent => j.now(STEP_CODE_SENT),
                account::JoinNote::CodeOk => j.now(STEP_RUNNING),
            }
        }
        if self.accounts.take_link_moved() {
            self.garant_announced = None;
        }
        // (v446) File commune : la partie d'un autre relais ne nous a pas pris, et on est
        // revenu sur le relais du compte : la recherche y reprend. Recherche annulée avant
        // d'y être entré : on n'y va plus.
        if self.accounts.take_search_again() {
            self.search_again();
        }
        if self.accounts.visiting() && self.searching.is_none() && self.session.is_none() {
            self.accounts.end_visit();
        }
        let mut changed = false;
        if let Some(k) = self.accounts.new_relay_key.take() {
            self.options.relay_key = k;
            changed = true;
        }
        if let Some(p) = self.accounts.new_pseudo.take() {
            if self.options.pseudo != p {
                self.options.pseudo = p;
                changed = true;
            }
        }
        if changed {
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
        }
    }

    fn multiplayer_screen(&mut self, input: &Input, size: (u32, u32)) {
        let mut c = Ctx::new(&mut self.ui, input, size);
        match multiplayer::mode_screen(&mut c) {
            multiplayer::Action::Open(multiplayer::Kind::Fps) => self.open_fps_home(),
            multiplayer::Action::Open(kind) => {
                self.server_selected = None;
                self.server_pick = None;
                self.accounts.refresh_servers(kind as u8);
                self.servers_asked = self.time;
                self.screen = Screen::Servers(kind);
            }
            multiplayer::Action::Back => self.screen = Screen::Title,
            _ => {
                if input.pressed(KeyCode::Escape) {
                    self.screen = Screen::Title;
                }
            }
        }
    }

    fn servers_screen(&mut self, input: &Input, size: (u32, u32), kind: multiplayer::Kind) {
        // (v427) La liste se relit toute seule tant qu'elle est à l'écran : les mondes des
        // autres relais (l'autre PC de la maison) y arrivent quelques secondes après
        // l'ouverture, sans cliquer sur « Actualiser ».
        if self.time - self.servers_asked > SERVERS_EVERY {
            self.servers_asked = self.time;
            self.accounts.refresh_servers(kind as u8);
        }
        // (v427) La liste a changé : la ligne choisie reste sur le même monde.
        if self.accounts.servers_rev != self.servers_rev_seen {
            self.servers_rev_seen = self.accounts.servers_rev;
            self.server_selected = self
                .server_pick
                .as_ref()
                .and_then(|k| self.accounts.servers.iter().position(|e| pick_key(e) == *k));
        }
        self.servers = self
            .accounts
            .servers
            .iter()
            .map(|e| multiplayer::ServerInfo {
                name: e.name.clone(),
                map: e.map.clone(),
                players: e.players,
                max_players: e.max_players,
                ping: 0,
                region: e.region.clone(),
                peak: e.peak,
                active: e.active,
                asleep: e.asleep,
                keeper: e.keeper.clone(),
                can_wake: {
                    let me = self.accounts.pseudo();
                    // (v350) Un relais qui garde les mondes endormis : tout joueur le
                    // réveille (le relais dit non s'il n'y entre pas ou n'en a pas la copie).
                    // (v427) Pas sur un relais injoignable.
                    // (v432) Sur un relais injoignable : depuis sa copie au dépôt, si le
                    // relais d'ici sait la lire.
                    // (v434) Pas un monde à liste d'invités d'un relais injoignable : il ne va
                    // pas au dépôt.
                    !me.is_empty()
                        && (!self.accounts.relay_off(e)
                            || (self.accounts.relay_stores_worlds() && !self.accounts.is_guest(e)))
                        && (self.accounts.relay_keeps_worlds()
                            || e.creator.eq_ignore_ascii_case(&me)
                            || e.host.eq_ignore_ascii_case(&me)
                            || e.keeper.eq_ignore_ascii_case(&me))
                },
                other_relay: e.elsewhere(),
                relay_off: self.accounts.relay_off(e),
                guest: self.accounts.is_guest(e),
                state: self.accounts.world_state(e),
            })
            .collect();
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        let action = multiplayer::list_screen(
            &mut c,
            input,
            kind,
            &self.servers,
            &mut self.server_selected,
            &mut self.server_search,
            time,
        );
        self.server_pick = self
            .server_selected
            .and_then(|i| self.accounts.servers.get(i))
            .map(pick_key);
        match action {
            multiplayer::Action::Refresh => {
                self.servers_asked = self.time;
                self.accounts.refresh_servers(kind as u8);
            }
            multiplayer::Action::Join(i)
                if self.accounts.servers.get(i).is_some_and(|e| {
                    self.accounts.relay_off(e)
                        && (!self.accounts.relay_stores_worlds() || self.accounts.is_guest(e))
                }) =>
            {
                // (v427) Sur un relais qui ne répond pas : rien à faire d'ici.
                self.notify(
                    "Ce monde est sur un relais qui ne répond pas (son PC est éteint, ou son jeu \
                     fermé) : il s'ouvrira quand ce relais sera de retour.",
                );
            }
            multiplayer::Action::Join(i) => {
                // (v325) Un monde endormi : « Réveiller ».
                if let Some(e) = self.accounts.servers.get(i).cloned().filter(|e| e.asleep) {
                    self.wake_world(&e);
                } else if let Some(e) = self.accounts.servers.get(i).cloned() {
                    // (v445) L'écran de chargement tout de suite (`Joining`).
                    if e.elsewhere() {
                        if self.accounts.join_elsewhere(&e) {
                            self.start_joining(&e.name, "Connexion à son relais");
                        } else if let Some(m) = self.accounts.error_text() {
                            self.notify(m);
                        }
                    } else {
                        self.start_joining(&e.name, "Connexion au monde");
                        self.accounts.room(minelib_net::client::Cmd::Join(e.id));
                    }
                }
            }
            multiplayer::Action::Create => {
                self.refresh_worlds();
                self.screen = Screen::HostPick;
            }
            _ => {}
        }
        if matches!(action, multiplayer::Action::Back) || input.pressed(KeyCode::Escape) {
            self.screen = Screen::Multiplayer;
        }
    }

    fn solo_screen(&mut self, input: &Input, size: (u32, u32)) {
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        // (v510) Sur téléphone : « Jouer » et « Nouveau monde » au-dessus de la liste, la liste
        // en entier (la toile défile), le reste dessous ; toucher le monde choisi le lance.
        let tel = menu::telephone();
        c.text_center(
            "Mondes",
            if tel { 8.0 * s } else { 12.0 * s },
            s * 2.0,
            WHITE,
        );
        let list_w = if tel {
            (c.w - 12.0 * s).min(360.0 * s)
        } else {
            260.0 * s
        };
        let list_x = (c.w - list_w) / 2.0;
        // (v363) Pendant la confirmation d'une suppression, la recherche et la liste ne
        // bougent pas.
        let confirming = self.solo_delete.is_some();
        // Recherche par nom, en haut de la liste.
        let field = c.text_field(
            "",
            &self.world_search.text,
            "rechercher un monde",
            list_x + list_w / 2.0,
            30.0 * s,
            list_w / s,
            self.world_search.focus,
            time,
        );
        if confirming {
        } else if field {
            self.world_search.focus = true;
        } else if c.click {
            self.world_search.focus = false;
        }
        if self.world_search.focus && !confirming {
            menu::edit_text(&mut self.world_search.text, input, 32);
        }
        let query = self.world_search.text.trim().to_lowercase();
        let shown: Vec<usize> = (0..self.worlds.len())
            .filter(|&i| {
                query.is_empty() || self.worlds[i].meta.name.to_lowercase().contains(&query)
            })
            .collect();
        if self.selected_world.is_some_and(|k| !shown.contains(&k)) {
            self.selected_world = None;
        }
        let list_y = if tel { 80.0 * s } else { 50.0 * s };
        let row_h = 26.0 * s;
        let bottom = c.h - 54.0 * s;
        let list_h = if tel {
            shown.len().max(1) as f32 * row_h + 4.0 * s
        } else {
            (bottom - list_y).max(row_h)
        };
        let visible = ((list_h - 4.0 * s) / row_h).floor().max(1.0) as usize;
        c.frame(list_x, list_y, list_w, list_h);

        if self.worlds.is_empty() {
            let small = (s / 2.0).floor().max(1.0);
            c.text_center(
                "Aucun monde pour l'instant : crée-en un !",
                list_y + 20.0 * s,
                small,
                GREY,
            );
        }
        self.world_scroll = self.world_scroll.min(shown.len().saturating_sub(visible));
        // (v510) Le doigt qui glisse sur la liste (téléphone) : elle le suit.
        if !confirming && shown.len() > visible && c.hovered(list_x, list_y, list_w, list_h) {
            let max = shown.len() - visible;
            let n = Ctx::liste_ici(row_h, self.world_scroll > 0, self.world_scroll < max);
            self.world_scroll = (self.world_scroll as i32 - n).clamp(0, max as i32) as usize;
        }
        if !confirming && input.scroll.abs() >= 1.0 && shown.len() > visible {
            let max = shown.len() - visible;
            let d = -input.scroll.signum() as i32;
            self.world_scroll = (self.world_scroll as i32 + d).clamp(0, max as i32) as usize;
        }
        let mut clicked = None;
        for (row, &k) in shown
            .iter()
            .enumerate()
            .skip(self.world_scroll)
            .take(visible)
        {
            let w = &self.worlds[k];
            let y = list_y + 2.0 * s + (row - self.world_scroll) as f32 * row_h;
            let detail = if w.minecraft {
                "Monde Minecraft   -   converti au lancement (originaux conservés)".to_string()
            } else {
                format!(
                    "graine {}   -   dernière partie {}",
                    w.meta.seed_label(),
                    save::format_date(w.meta.last_played)
                )
            };
            if c.list_row(
                list_x + 2.0 * s,
                y,
                list_w - 4.0 * s,
                row_h - s,
                &w.meta.name,
                &detail,
                self.selected_world == Some(k),
            ) {
                clicked = Some(k);
            }
        }
        let cx = c.w / 2.0;
        let by = c.h - 48.0 * s;
        // (v363) Une confirmation de suppression est ouverte : rien d'autre ne se clique.
        let free = !confirming;
        // (v510) Sur téléphone : deux par ligne, à la largeur de la liste.
        let half = (list_w / s - 8.0) / 2.0;
        let (lx, rx) = (cx - (half + 8.0) / 2.0 * s, cx + (half + 8.0) / 2.0 * s);
        let play = if tel {
            c.button(
                "Jouer",
                lx,
                54.0 * s,
                half,
                free && self.selected_world.is_some(),
            )
        } else {
            c.button(
                "Jouer",
                cx - 130.0 * s,
                by,
                120.0,
                free && self.selected_world.is_some(),
            )
        };
        // (v363) « Je dois pouvoir supprimer un monde solo depuis la liste, avec un bouton et
        // une confirmation » (pas un monde Minecraft : ses fichiers sont les originaux).
        let deletable = self
            .selected_world
            .is_some_and(|k| self.worlds.get(k).is_some_and(|w| !w.minecraft));
        let (delete, new, fps_maps, back) = if tel {
            let new = c.button("Nouveau monde", rx, 54.0 * s, half, free);
            let y = list_y + list_h + 6.0 * s;
            let delete = c.button("Supprimer", lx, y, half, free && deletable);
            // (v232) Cartes FPS (de ce PC et du relais) : contre des bots.
            let fps_maps = c.button("Cartes FPS", rx, y, half, free);
            let back = c.button("Retour", cx, y + 24.0 * s, list_w / s, free);
            c.contenu(y + 48.0 * s);
            (delete, new, fps_maps, back)
        } else {
            let delete = c.button("Supprimer", cx, by, 120.0, free && deletable);
            let new = c.button("Nouveau monde", cx + 130.0 * s, by, 120.0, free);
            // (v232) Cartes FPS (de ce PC et du relais) : contre des bots.
            let fps_maps = c.button("Cartes FPS", cx - 65.0 * s, by + 24.0 * s, 120.0, free);
            let back = c.button("Retour", cx + 65.0 * s, by + 24.0 * s, 120.0, free);
            (delete, new, fps_maps, back)
        };
        // (v363) La confirmation, par-dessus la liste. (v510) Dans ce qui se voit de l'écran.
        let mut confirm_delete = false;
        let mut cancel_delete = false;
        if let Some(w) = self.solo_delete.and_then(|k| self.worlds.get(k)) {
            c.dim(0.75);
            let ds = c.ds();
            let (vy, vh) = c.vue();
            let top = if tel { vy + 10.0 * s } else { vy + vh * 0.3 };
            c.text_center(
                &format!("Supprimer « {} » ?", w.meta.name),
                top,
                s * 2.0,
                WHITE,
            );
            c.text_center(
                "C'est définitif : le monde et ses fichiers sont effacés de ce PC.",
                top + 26.0 * s,
                ds,
                GREY,
            );
            c.text_center(
                "S'il a été mis en ligne, le monde en ligne n'est pas touché.",
                top + 26.0 * s + if tel { 10.0 } else { 8.0 } * ds,
                ds,
                GREY,
            );
            confirm_delete = c.button("Supprimer définitivement", cx, top + 56.0 * s, 200.0, true);
            cancel_delete = c.button("Annuler", cx, top + 80.0 * s, 200.0, true);
        }

        if self.solo_delete.is_some() {
            if confirm_delete {
                self.delete_solo_world();
            } else if cancel_delete || input.pressed(KeyCode::Escape) {
                self.solo_delete = None;
            }
            return;
        }
        if delete {
            self.solo_delete = self.selected_world;
            return;
        }
        let mut launch = None;
        if let Some(k) = clicked {
            // Double clic : jouer directement. (v510) Sur téléphone : toucher le monde déjà
            // choisi.
            if self.last_row_click.0 == Some(k)
                && (time - self.last_row_click.1 < 0.4 || tel && self.selected_world == Some(k))
            {
                launch = Some(k);
            }
            self.selected_world = Some(k);
            self.last_row_click = (Some(k), time);
        }
        if play {
            launch = self.selected_world;
        }
        if let Some(k) = launch {
            let dir = self.worlds[k].dir.clone();
            if self.worlds[k].minecraft {
                self.pending_open = Some((dir, 0));
                self.screen = Screen::Loading;
            } else {
                self.play(dir);
            }
        }
        if fps_maps {
            self.open_solo_maps();
            return;
        }
        if new {
            self.new_name = format!("Nouveau monde {}", self.worlds.len() + 1);
            self.new_seed.clear();
            self.focus = Field::Name;
            self.screen = Screen::NewWorld;
        }
        if back || input.pressed(KeyCode::Escape) {
            self.screen = Screen::Title;
        }
    }

    /// (v363) Supprime le monde solo confirmé (`solo_delete`) : son dossier est effacé, il sort
    /// de la liste. Jamais un monde Minecraft (ses fichiers sont les originaux).
    fn delete_solo_world(&mut self) {
        let Some(k) = self.solo_delete.take() else {
            return;
        };
        let Some(w) = self.worlds.get(k).filter(|w| !w.minecraft) else {
            return;
        };
        let (dir, name) = (w.dir.clone(), w.meta.name.clone());
        // (Seulement un dossier dans celui des mondes du jeu, et pas celui de la partie
        // ouverte.)
        if !dir.starts_with(&self.paths.saves) || dir == self.paths.saves {
            self.notify(format!("« {name} » n'est pas dans le dossier des mondes : rien n'est effacé."));
            return;
        }
        if self.session.as_ref().is_some_and(|s| s.dir == dir) {
            self.notify(format!("« {name} » est ouvert : rien n'est effacé."));
            return;
        }
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => {
                log::info!("monde solo supprimé : {}", dir.display());
                self.worlds.remove(k);
                self.selected_world = None;
                self.last_row_click = (None, 0.0);
                self.notify(format!("Monde « {name} » supprimé."));
            }
            Err(e) => {
                log::warn!("monde solo {} : suppression impossible : {e}", dir.display());
                self.notify(format!("« {name} » n'a pas pu être supprimé : {e}"));
            }
        }
    }

    fn new_world_screen(&mut self, input: &Input, size: (u32, u32)) {
        match self.focus {
            Field::Name => menu::edit_text(&mut self.new_name, input, 32),
            Field::Seed => menu::edit_text(&mut self.new_seed, input, 24),
        }
        if input.pressed(KeyCode::Tab) {
            self.focus = if self.focus == Field::Name {
                Field::Seed
            } else {
                Field::Name
            };
        }
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        // (v510) Sur téléphone : en haut, les boutons juste sous les champs (le clavier à
        // l'écran cache le bas).
        let tel = menu::telephone();
        c.text_center(
            "Nouveau monde",
            if tel { 8.0 * s } else { 12.0 * s },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let mut y = if tel { 46.0 * s } else { c.h * 0.3 };
        if c.text_field(
            "Nom du monde",
            &self.new_name,
            "Mon monde",
            cx,
            y,
            220.0,
            self.focus == Field::Name,
            time,
        ) {
            self.focus = Field::Name;
        }
        y += 40.0 * s;
        if c.text_field(
            "Graine",
            &self.new_seed,
            "vide = aléatoire",
            cx,
            y,
            220.0,
            self.focus == Field::Seed,
            time,
        ) {
            self.focus = Field::Seed;
        }
        let by = if tel { y + 28.0 * s } else { c.h - 48.0 * s };
        let ok = !self.new_name.trim().is_empty();
        let create = c.button("Créer le monde", cx - 80.0 * s, by, 150.0, ok);
        let cancel = c.button("Annuler", cx + 80.0 * s, by, 150.0, true);
        if tel {
            c.contenu(by + 24.0 * s);
        }
        if create || (ok && input.pressed(KeyCode::Enter)) {
            let seed = save::parse_seed(&self.new_seed);
            match save::create_world(&self.paths.saves, &self.new_name, seed) {
                Ok(dir) => self.play(dir),
                Err(e) => self.notify(format!("Création impossible : {e:#}")),
            }
        }
        if cancel || input.pressed(KeyCode::Escape) {
            self.screen = Screen::Solo;
        }
    }

    fn packs_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        // (v501) En mode FPS, la ligne « active » est le choix du joueur, pris en quittant le mode.
        let fps_textures = self.fps_textures();
        let current = if fps_textures {
            self.options.resource_pack.clone()
        } else {
            self.current_pack.clone()
        };
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.7);
        } else {
            c.background();
        }
        let s = c.s;
        // (v510) Sur téléphone : la liste en entier (la toile défile), les boutons dessous ;
        // pas de dossier à ouvrir (un téléphone n'en montre pas).
        let tel = menu::telephone();
        c.text_center(
            "Textures",
            if tel { 8.0 * s } else { 12.0 * s },
            s * 2.0,
            WHITE,
        );
        let mut list_y = 36.0 * s;
        // (v501) En mode FPS : celles du jeu, obligatoires ; le choix vaut pour après.
        if fps_textures {
            let ds = c.ds();
            let t = "Mode FPS : les textures du jeu sont obligatoires. Ton choix reviendra en \
                     quittant le mode FPS.";
            if tel {
                let n = c.text_center_wrapped(t, 28.0 * s, ds, 10.0 * ds, GOLD);
                list_y = 28.0 * s + n as f32 * 10.0 * ds + 6.0 * s;
            } else {
                c.text_center(t, 28.0 * s, ds, GOLD);
            }
        }
        let list_w = if tel {
            (c.w - 12.0 * s).min(360.0 * s)
        } else {
            260.0 * s
        };
        let list_x = (c.w - list_w) / 2.0;
        let row_h = 26.0 * s;
        let list_h = if tel {
            self.packs.len().max(1) as f32 * row_h + 4.0 * s
        } else {
            (c.h - 60.0 * s - list_y).max(row_h)
        };
        c.frame(list_x, list_y, list_w, list_h);
        let visible = ((list_h - 4.0 * s) / row_h).floor().max(1.0) as usize;
        let mut chosen = None;
        for (k, p) in self.packs.iter().enumerate().take(visible) {
            let y = list_y + 2.0 * s + k as f32 * row_h;
            let active = p.name == current;
            let kind = if p.path.is_dir() {
                "dossier"
            } else {
                "archive .zip"
            };
            let detail = if active && fps_textures {
                format!("{kind}   -   choisi (après le mode FPS)")
            } else if active {
                format!("{kind}   -   actif")
            } else {
                format!("{kind}   -   cliquer pour l'utiliser")
            };
            if c.list_row(
                list_x + 2.0 * s,
                y,
                list_w - 4.0 * s,
                row_h - s,
                &p.name,
                &detail,
                active,
            ) && !active
            {
                chosen = Some(k);
            }
        }
        let cx = c.w / 2.0;
        let (open, refresh, done) = if tel {
            let by = list_y + list_h + 6.0 * s;
            let half = (list_w / s - 8.0) / 2.0;
            let d = (half + 8.0) / 2.0 * s;
            let refresh = c.button("Actualiser", cx - d, by, half, true);
            let done = c.button("Terminé", cx + d, by, half, true);
            c.contenu(by + 24.0 * s);
            (false, refresh, done)
        } else {
            let by = c.h - 48.0 * s;
            let open = c.button("Ouvrir le dossier", cx - 80.0 * s, by, 150.0, true);
            let refresh = c.button("Actualiser", cx + 80.0 * s, by, 150.0, true);
            let done = c.button("Terminé", cx, by + 24.0 * s, 150.0, true);
            (open, refresh, done)
        };
        if let Some(k) = chosen {
            self.pack_request = Some(self.packs[k].clone());
        }
        if open {
            open_folder(&self.paths.resourcepacks);
        }
        if refresh {
            self.packs = list_packs(&self.paths.resourcepacks);
        }
        if done || input.pressed(KeyCode::Escape) {
            self.screen = self.packs_return;
        }
    }

    fn loading_screen(&mut self, input: &Input, size: (u32, u32)) {
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        let s = c.s;
        // (v490) Comme tout chargement : le logo, le nom, la barre en bas (`loading_frame`).
        let y = loading_frame(&mut c, None, time, 24.0);
        c.text_center("Conversion du monde Minecraft...", y, s, WHITE);
        let small = (s / 2.0).floor().max(1.0);
        c.text_center("Les fichiers d'origine ne sont pas modifiés ; la sauvegarde se fera au format Minelib.", y + 14.0 * s, small, GREY);
    }

    fn pause_menu(&mut self, input: &Input, size: (u32, u32)) {
        // (v449) Liaison directe ami par ami : la question, quand elle est à poser.
        if self.direct_ask.is_none() {
            self.direct_ask = self.accounts.take_direct_ask();
        }
        if self.direct_ask.is_some() {
            self.direct_ask_screen(input, size, true);
            return;
        }
        self.friends_refresh();
        let (in_world, note) = self.friends_context();
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.dim(0.55);
        let s = c.s;
        // (v510) Sur téléphone : une colonne qui commence en haut, « Quitter » juste dessous,
        // les amis plus bas (la toile défile).
        let tel = menu::telephone();
        // (v233) Module d'amis à droite (comme celui du lobby FPS) : les inviter dans ce
        // monde, en rejoindre un ; le menu reste au milieu tant qu'il a la place.
        let pw = friends::panel_width(&c);
        let px = c.w - pw - 6.0 * s;
        let mut friends_action = friends::FriendsAction::None;
        if !tel {
            let rect = (px, 8.0 * s, pw, c.h - 16.0 * s);
            friends_action = Self::friends_panel(
                &mut c,
                input,
                &mut self.friends_ui,
                &self.accounts,
                in_world,
                note.as_ref().map(|(n, p)| (n.as_str(), p.as_deref())),
                rect,
                time,
            );
        }
        let cx = if tel {
            c.w / 2.0
        } else {
            (c.w / 2.0).min(px - 126.0 * s)
        };
        let (bw, bw2) = if tel {
            let b = (c.w / s - 16.0).min(260.0);
            (b, b)
        } else {
            (200.0, 240.0)
        };
        let title = "Jeu en pause";
        let tw = Ui::text_width(title, s * 2.0);
        c.ui.text(
            cx - tw / 2.0,
            if tel { 8.0 * s } else { c.h * 0.2 },
            s * 2.0,
            WHITE,
            title,
        );
        let mut y = if tel { 34.0 * s } else { c.h * 0.36 };
        let resume = c.button("Reprendre", cx, y, bw, true);
        y += 24.0 * s;
        let settings = c.button("Paramètres", cx, y, bw, true);
        // Serveur de construction : une copie du monde tel qu'il est, dans ses mondes solo.
        // (v328) Pas quand ses OP ont verrouillé la graine du monde (par défaut : seuls eux).
        let on_build = self.session.as_ref().is_some_and(|s| s.build.is_some());
        let may_download = self.session.as_ref().is_some_and(|s| s.seed_allowed());
        let download = on_build && {
            y += 24.0 * s;
            c.button("Télécharger la carte", cx, y, bw, may_download)
        };
        let locked_note = (on_build && !may_download)
            .then(|| "Carte verrouillée par les OP du serveur (/seed lock).".to_string());
        if let Some(t) = locked_note
            .as_ref()
            .or(self.download_note.as_ref())
            .filter(|_| on_build)
        {
            // (v328) Sous le bouton (haut de 20), plus sur son bas. (v510) Sur téléphone : à
            // la largeur de l'écran.
            if tel {
                c.text_center(t, y + 23.0 * s, c.ds(), GREY);
            } else {
                let tw = Ui::text_width(t, s);
                c.ui.text(cx - tw / 2.0, y + 23.0 * s, s, GREY, t.clone());
            }
        }
        // Partie FPS en ligne : votes d'équipe (comme dans CS).
        let choices = self.session.as_ref().and_then(|s| s.vote_choices());
        let mut vote: Option<(u8, u64)> = None;
        if let Some((mates, timeouts, can_pause)) = &choices {
            y += 24.0 * s;
            let label = format!("Proposer une pause tactique ({timeouts} / 3)");
            if c.button(&label, cx, y, bw2, *can_pause && *timeouts > 0) {
                vote = Some((minelib_net::game::VOTE_PAUSE, u64::MAX));
            }
            y += 24.0 * s;
            if c.button(
                "Proposer d'exclure un coéquipier",
                cx,
                y,
                bw2,
                !mates.is_empty(),
            ) {
                self.kick_pick = !self.kick_pick;
            }
            if self.kick_pick {
                for (id, name) in mates {
                    y += 22.0 * s;
                    if c.button(&format!("Exclure {name}"), cx, y, 160.0, true) {
                        vote = Some((minelib_net::game::VOTE_KICK, *id));
                    }
                }
            }
            // Abandon : toute l'équipe doit dire oui (l'autre équipe gagne).
            y += 24.0 * s;
            if c.button("Proposer d'abandonner la partie", cx, y, bw2, *can_pause) {
                vote = Some((minelib_net::game::VOTE_SURRENDER, u64::MAX));
            }
        }
        // (v495) Partie FPS d'un serveur de construction, avant son départ : changer d'équipe.
        let mut switch_team = None;
        if let Some(t) = self.session.as_ref().and_then(|s| s.team_choice()) {
            y += 24.0 * s;
            let label = if t == minelib_net::game::CT {
                "Passer chez les terroristes"
            } else {
                "Passer chez les antiterroristes"
            };
            if c.button(label, cx, y, bw2, true) {
                switch_team = Some(1 - t);
            }
        }
        let online = self
            .session
            .as_ref()
            .is_some_and(|s| s.ranked_match() || s.build.as_ref().is_some_and(|b| !b.is_owner()));
        let label = if online {
            "Quitter la partie"
        } else {
            "Sauvegarder et quitter"
        };
        let quit_y = if tel {
            y + 32.0 * s
        } else {
            (c.h * 0.72).max(y + 40.0 * s)
        };
        let quit = c.button(label, cx, quit_y, bw, true);
        let (line, color) = self.updater.line();
        if tel {
            let ds = c.ds();
            let mut yy = quit_y + 28.0 * s;
            yy += c.text_center_wrapped(&line, yy, ds, 10.0 * ds, color) as f32 * 10.0 * ds;
            yy += 8.0 * s;
            if self.accounts.logged_in() {
                let pw = (c.w - 12.0 * s).min(320.0 * s);
                let rect = ((c.w - pw) / 2.0, yy, pw, 150.0 * s);
                friends_action = Self::friends_panel(
                    &mut c,
                    input,
                    &mut self.friends_ui,
                    &self.accounts,
                    in_world,
                    note.as_ref().map(|(n, p)| (n.as_str(), p.as_deref())),
                    rect,
                    time,
                );
                yy += 156.0 * s;
            }
            c.contenu(yy);
        } else {
            c.ui.text(4.0 * s, c.h - 12.0 * s, s, color, line);
        }
        if let Some((kind, target)) = vote {
            self.kick_pick = false;
            if let Some(sess) = &mut self.session {
                sess.call_vote(kind, target);
                sess.keys.mouse_muted = true;
            }
            self.screen = Screen::Playing;
        }
        if let Some(team) = switch_team {
            if let Some(sess) = &mut self.session {
                sess.choose_team(team);
                sess.keys.mouse_muted = true;
            }
            self.screen = Screen::Playing;
        }
        if resume {
            self.kick_pick = false;
            self.screen = Screen::Playing;
            if let Some(sess) = &mut self.session {
                sess.keys.mouse_muted = true;
            }
        }
        if settings {
            self.settings_return = Screen::Paused;
            self.screen = Screen::Settings;
        }
        self.friends_act(friends_action);
        if download {
            let saves = self.paths.saves.clone();
            if let Some(sess) = &mut self.session {
                self.download_note = Some(match sess.download_copy(&saves) {
                    Ok(dir) => {
                        log::info!("carte copiée dans {}", dir.display());
                        "Copie enregistrée dans tes mondes solo.".into()
                    }
                    Err(e) => format!("Copie impossible : {e:#}"),
                });
            }
        }
        if quit {
            self.download_note = None;
            self.leave_world();
        }
    }

    fn settings_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.7);
        } else {
            c.background();
        }
        let s = c.s;
        // (v510) Sur téléphone : une colonne qui commence en haut, « Terminé » juste dessous,
        // le skin plus bas (la toile défile).
        let tel = menu::telephone();
        c.text_center(
            "Paramètres",
            if tel { 8.0 * s } else { c.h * 0.18 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let bw = if tel {
            (c.w / s - 16.0).min(240.0)
        } else {
            200.0
        };
        let mut y = if tel { 34.0 * s } else { c.h * 0.36 };
        let graphics = c.button("Paramètres graphiques", cx, y, bw, true);
        y += 24.0 * s;
        let controls = c.button("Régler les commandes", cx, y, bw, true);
        y += 24.0 * s;
        let packs = c.button("Textures", cx, y, bw, true);
        y += 24.0 * s;
        // Langue : « < Français > » ; les flèches (ou un clic au milieu) passent d'une langue
        // à l'autre. Chaque langue est écrite dans sa langue (jamais traduite).
        let n = i18n::LANGS.len();
        let cur = i18n::current().min(n.saturating_sub(1));
        let lang = i18n::LANGS.get(cur).map_or("Français", |l| l.1);
        let prev = c.button("<", cx - bw / 2.0 * s + 11.0 * s, y, 22.0, n > 1);
        let mid = c.button(&format!("Langue : {lang}"), cx, y, bw - 48.0, n > 1);
        let next = c.button(">", cx + bw / 2.0 * s - 11.0 * s, y, 22.0, n > 1);
        let mut picked = None;
        if n > 1 && (prev || next || mid) {
            let k = if prev {
                (cur + n - 1) % n
            } else {
                (cur + 1) % n
            };
            picked = Some(i18n::LANGS[k].0);
        }
        y += 24.0 * s;
        // Son : sortie, micro et volumes.
        let sound = c.button("Son", cx, y, bw, true);
        y += 24.0 * s;
        // (v307) Journal réseau : partage et réception.
        let advanced = c.button("Paramètres avancés", cx, y, bw, true);
        y += 30.0 * s;
        let done_y = if tel { y } else { (c.h * 0.72).max(y) };
        let done = c.button("Terminé", cx, done_y, bw, true);
        // Skin : aperçu en 3D qui tourne, à droite, et le bouton pour en changer. (v510) Sur
        // téléphone : sous « Terminé ».
        let mut want_pick = false;
        let px = if tel {
            cx
        } else {
            (c.w * 0.82).max(cx + 130.0 * s)
        };
        if px + 40.0 * s < c.w {
            let ph = if tel {
                110.0 * s
            } else {
                (c.h * 0.42).min(150.0 * s)
            };
            let py = if tel { done_y + 40.0 * s } else { c.h * 0.22 };
            if tel {
                c.contenu(py + ph + 64.0 * s);
            }
            c.frame(px - 45.0 * s, py - 6.0 * s, 90.0 * s, ph + 60.0 * s);
            // (v364) « Mon skin en 3D, je dois pouvoir l'attraper avec ma souris pour le
            // tourner moi-même à 360 degrés, à l'infini, sans bug » (`skin::Spin`) : clic
            // gauche dessus, il suit la souris sans limite ; lâché, il reste là. Il tourne
            // seul jusqu'à ce qu'on le touche, à chaque ouverture des paramètres. Un clic pris
            // par un bouton ne l'attrape pas ; le cadre s'arrête au-dessus des siens.
            // (v366) « Vers le haut je dois voir les pieds, vers le bas la tête » : il se
            // penche aussi.
            if self.skin_spin_frame + 1 != self.frame_no {
                self.skin_spin.reopened();
            }
            self.skin_spin_frame = self.frame_no;
            let on_button =
                graphics || controls || packs || prev || mid || next || sound || advanced || done;
            self.skin_spin.update(
                c.cursor,
                c.click && !on_button,
                c.held,
                (px - 45.0 * s, py - 6.0 * s, 90.0 * s, ph + 12.0 * s),
                std::f32::consts::PI / (90.0 * s),
                self.frame_dt,
            );
            c.ui.model(skin::preview(
                self.my_skin.clone(),
                px,
                py + ph / 2.0,
                ph,
                self.skin_spin.yaw,
                self.skin_spin.pitch,
            ));
            let busy = self.skin_pick.is_some();
            want_pick = c.button("Changer de skin", px, py + ph + 8.0 * s, 84.0, !busy);
            if self.my_skin.is_some()
                && c.button("Retirer le skin", px, py + ph + 30.0 * s, 84.0, !busy)
            {
                let _ = std::fs::remove_file(self.paths.root.join("skin.png"));
                self.my_skin = None;
                if let Some(sess) = &mut self.session {
                    sess.skins.set_mine(None);
                }
                self.skin_sent = false;
            }
            if let Some((m, ok)) = &self.skin_msg {
                let col = if *ok { GOLD } else { [1.0, 0.45, 0.4, 1.0] };
                let t = crate::menu::fit(m, 120.0 * s, (s / 2.0).floor().max(1.0));
                let tw = Ui::text_width(&t, (s / 2.0).floor().max(1.0));
                c.ui.text(
                    px - tw / 2.0,
                    py + ph + 52.0 * s,
                    (s / 2.0).floor().max(1.0),
                    col,
                    t,
                );
            }
        }
        if want_pick {
            self.pick_skin();
        }
        if let Some(code) = picked {
            i18n::set(code);
            self.options.language = code.to_string();
            let _ = self.options.save(&self.paths.options);
            return;
        }
        if graphics {
            self.screen = Screen::Graphics;
        }
        if advanced {
            self.screen = Screen::Advanced;
            self.lan_confirm = false;
            // (v370) Verrouillés de nouveau à chaque visite, le verrou relu.
            self.parental = ParentalUi {
                verrous: parental::lire(),
                ..Default::default()
            };
            self.apply_palier();
        }
        if sound {
            // (v215) Le dernier relevé tout de suite (le refaire prend jusqu'à une seconde
            // sous Windows : l'écran s'ouvrait après), et un neuf en arrière-plan.
            self.sound_devices = self.sound_scan.get();
            self.sound_scan.refresh();
            self.sound_scan_at = self.time;
            self.sound_scroll = [0; 2];
            self.screen = Screen::Sound;
        }
        if controls {
            // (v499) L'onglet de l'appareil dont on se sert (« si ma manette est connectée, c'est
            // le menu manette qui apparaît en premier ») ; celui du mode où l'on joue.
            self.keys_device = manette::Onglet::premier(
                self.options.play_style,
                input.pad.is_some(),
                minelib_platform::MOBILE || self.session.as_ref().is_some_and(|s| s.au_doigt()),
            );
            if let Some(s) = &self.session {
                self.keys_tab_fps = s.game.mode == save::GameMode::Fps;
                self.options.fps_keys_seen |= self.keys_tab_fps;
            }
            self.keys_scroll = 0;
            self.sens_text = format_sens(if self.keys_tab_fps {
                self.options.sensitivity_fps
            } else {
                self.options.sensitivity
            });
            self.sens_focus = false;
            self.screen = Screen::Controls;
        }
        if packs {
            self.packs = list_packs(&self.paths.resourcepacks);
            self.packs_return = Screen::Settings;
            self.screen = Screen::Packs;
        }
        if done || input.pressed(KeyCode::Escape) {
            self.slider_drag = None;
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
            self.screen = self.settings_return;
        }
    }

    /// (v311) `/deleteworld` : le créateur d'un monde en ligne confirme d'un clic qu'il le
    /// supprime ; si son compte a la double authentification, le relais demande un code,
    /// tapé ici. Le relais vérifie que c'est bien le créateur.
    fn delete_world_screen(&mut self, input: &Input, size: (u32, u32)) {
        let time = self.time;
        if self.delete_code_needed {
            menu::edit_text(&mut self.delete_code, input, 6);
            self.delete_code.retain(|c| c.is_ascii_digit());
        }
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.dim(0.7);
        let s = c.s;
        let ds = (s / 2.0).floor().max(1.0);
        // (v510) Sur téléphone : en haut (la toile défile).
        let tel = menu::telephone();
        c.text_center(
            "Supprimer ce monde ?",
            if tel { 8.0 * s } else { c.h * 0.2 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let mut y = if tel { 32.0 * s } else { c.h * 0.32 };
        // (v326) La copie en ligne de ceux qui y sont est effacée (v325) : dit ici.
        for line in [
            "Tous ses joueurs en sortent, et le relais oublie ses OP, ses bannis, sa liste blanche",
            "et les positions de ses joueurs. C'est définitif. La copie en ligne de ceux qui y sont",
            "(la tienne aussi) est effacée ; ton monde solo d'origine n'est pas touché. Pour en",
            "garder une copie dans tes mondes solo : « Télécharger la carte » (menu Échap), avant.",
        ] {
            c.text_center(line, y, ds, GREY);
            y += 7.0 * ds;
        }
        y += 22.0 * s;
        if self.delete_code_needed {
            c.text_field(
                "Code de double authentification",
                &self.delete_code,
                "6 chiffres",
                cx,
                y,
                120.0,
                true,
                time,
            );
            y += 30.0 * s;
        }
        let ready = !self.delete_code_needed || self.delete_code.len() == 6;
        let confirm = c.button("Supprimer définitivement", cx, y, 200.0, ready);
        y += 24.0 * s;
        let cancel = c.button("Annuler", cx, y, 200.0, true);
        if tel {
            c.contenu(y + 24.0 * s);
        }
        if confirm {
            let code = self
                .delete_code
                .parse::<u32>()
                .ok()
                .filter(|_| self.delete_code_needed);
            self.accounts
                .room(minelib_net::client::Cmd::DeleteWorld(code));
            self.delete_code.clear();
            self.screen = Screen::Playing;
        } else if cancel || input.pressed(KeyCode::Escape) {
            self.delete_code.clear();
            self.screen = Screen::Playing;
        }
    }

    /// (v326) Nouveau monde en ligne alors que le joueur en a déjà le nombre permis : il
    /// confirme la suppression de son plus ancien monde endormi, avec la même protection que
    /// `/deleteworld` (un code si son compte a la double authentification). Le relais vérifie.
    fn world_limit_screen(&mut self, input: &Input, size: (u32, u32)) {
        let Some(ask) = &mut self.limit_ask else {
            self.screen = Screen::Servers(multiplayer::Kind::Build);
            return;
        };
        let time = self.time;
        if ask.totp {
            menu::edit_text(&mut ask.code, input, 6);
            ask.code.retain(|c| c.is_ascii_digit());
        }
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        let ds = (s / 2.0).floor().max(1.0);
        let title = format!(
            "Tu as déjà {} mondes en ligne",
            minelib_net::proto::WORLDS_PER_CREATOR
        );
        // (v510) Sur téléphone : en haut (la toile défile).
        let tel = menu::telephone();
        c.text_center(
            &title,
            if tel { 8.0 * s } else { c.h * 0.2 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let mut y = if tel { 32.0 * s } else { c.h * 0.32 };
        let first = format!(
            "Pour ouvrir celui-ci, ton plus ancien monde endormi, « {} », est supprimé :",
            ask.name
        );
        for line in [
            first.as_str(),
            "le relais oublie ses OP, ses bannis, sa liste blanche et les positions de ses joueurs,",
            "et sa copie en ligne sur ce PC est effacée. C'est définitif. Ton monde solo d'origine",
            "n'est pas touché. (Pour garder ce monde-là, réveille-le plutôt, et ferme-en un autre.)",
        ] {
            c.text_center(line, y, ds, GREY);
            y += 7.0 * ds;
        }
        y += 22.0 * s;
        if ask.totp {
            c.text_field(
                "Code de double authentification",
                &ask.code,
                "6 chiffres",
                cx,
                y,
                120.0,
                true,
                time,
            );
            if ask.wrong {
                c.text_center("Code refusé : réessaie.", y + 14.0 * s, ds, RED);
            }
            y += 30.0 * s;
        }
        let ready = !ask.totp || ask.code.len() == 6;
        let label = format!("Supprimer « {} » et ouvrir", ask.name);
        let confirm = c.button(&label, cx, y, 260.0, ready);
        y += 24.0 * s;
        let cancel = c.button("Annuler", cx, y, if tel { 200.0 } else { 260.0 }, true);
        if tel {
            c.contenu(y + 24.0 * s);
        }
        if confirm {
            let code = ask.code.parse::<u32>().ok().filter(|_| ask.totp);
            ask.sent_code = code.is_some();
            ask.code.clear();
            let (dir, fresh, map, world) =
                (ask.dir.clone(), ask.fresh, ask.map.clone(), ask.world.clone());
            self.host_online(dir, fresh, map, Open::Replacing { world, code });
        } else if cancel || input.pressed(KeyCode::Escape) {
            if let Some(ask) = self.limit_ask.take() {
                if ask.fresh && online_copies::is_copy(&self.paths.root, &ask.dir) {
                    let _ = std::fs::remove_dir_all(&ask.dir);
                }
            }
            self.screen = Screen::Servers(multiplayer::Kind::Build);
            self.accounts.refresh_servers(multiplayer::Kind::Build as u8);
        }
    }

    /// (v307) Paramètres → Paramètres avancés. Deux réglages du journal réseau : le
    /// partager avec le relais (la question posée une fois au menu d'accueil), et, quand ce
    /// PC est le relais, recevoir ceux des joueurs qui les partagent.
    fn advanced_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        // (v370) Le contrôle parental : la réponse de Windows, la confirmation d'âge, le code
        // qui verrouille ces paramètres, la page du contenu du jeu.
        self.parental_answer();
        if self.parental.age.is_some() {
            self.age_confirm_screen(input, size, over_game);
            return;
        }
        if self.parental.verrous.actif() && !self.parental.ouvert {
            self.parental_lock_screen(input, size, over_game);
            return;
        }
        if self.parental.page {
            self.parental_screen(input, size, over_game);
            return;
        }
        if self.lan_confirm {
            self.lan_confirm_screen(input, size, over_game);
            return;
        }
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.7);
        } else {
            c.background();
        }
        let s = c.s;
        let ds = c.ds();
        // (v510) Sur téléphone : une colonne qui défile avec la toile, les explications coupées
        // en lignes à la largeur de l'écran, « Terminé » dessous.
        let tel = menu::telephone();
        let bw = if tel {
            (c.w / s - 16.0).min(300.0)
        } else {
            300.0
        };
        // (v427) Six réglages : le titre monte, et l'écart entre eux se resserre quand la
        // fenêtre est basse, pour que « Terminé » reste à l'écran (avant, il en sortait déjà
        // sous 1000 pixels de haut).
        let lines = 1 + 2 + 2 + 4 + 4 + 2;
        let fixed = 6.0 * 23.0 * s + lines as f32 * 7.0 * ds + 20.0 * s;
        let top = if tel { 34.0 * s } else { c.h * 0.2 };
        let gap = if tel {
            8.0 * s
        } else {
            ((c.h - 6.0 * s - top - fixed) / 6.0).clamp(2.0 * s, 12.0 * s)
        };
        c.text_center(
            "Paramètres avancés",
            if tel { 8.0 * s } else { c.h * 0.1 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let mut y = top;
        // (v370) Le contenu du jeu (paliers d'âge) et le contrôle parental.
        let label = format!(
            "Contenu du jeu : {}{}",
            parental::effectif().libelle(),
            if self.parental.verrous.actif() { " (code)" } else { "" }
        );
        // (v379) La page du contenu du jeu montre les trois paliers en liste.
        let open_parental = c.button(&label, cx, y, bw, true);
        y += 23.0 * s;
        y = notes_lignes(
            &mut c,
            &["Tout public, 12 ans et plus (le mode FPS), 18 ans et plus (tout), et le contrôle parental."],
            y,
            ds,
            GREY,
        );
        y += gap;
        let share = self.options.share_netlog == Some(true);
        let label = if share {
            "Partager mon journal réseau : oui"
        } else {
            "Partager mon journal réseau : non"
        };
        let flip_share = c.button(label, cx, y, bw, true);
        y += 23.0 * s;
        y = notes_lignes(
            &mut c,
            &[
                "Des lignes sur l'état de ton réseau (débits, retards, tunnels), sans pseudo ni adresse,",
                "envoyées au relais auquel tu es connecté, si son hôte a demandé à les recevoir.",
            ],
            y,
            ds,
            GREY,
        );
        y += gap;
        let recv = self.options.receive_netlogs;
        let label = if recv {
            "Recevoir les journaux réseau des joueurs : oui"
        } else {
            "Recevoir les journaux réseau des joueurs : non"
        };
        let flip_recv = c.button(label, cx, y, bw, true);
        y += 23.0 * s;
        y = notes_lignes(
            &mut c,
            &[
                "Quand ce PC est le relais : les journaux des joueurs qui les partagent, le relevé du relais",
                "et ses alertes (tentatives de le faire tomber) sont rangés dans journaux_reseau.txt.",
            ],
            y,
            ds,
            GREY,
        );
        y += gap;
        // (v308) Passeur.
        let pass = self.options.passeur == Some(true);
        let label = if pass {
            "Relayer pour les autres joueurs : oui"
        } else {
            "Relayer pour les autres joueurs : non"
        };
        let flip_pass = c.button(label, cx, y, bw, true);
        y += 23.0 * s;
        y = notes_lignes(
            &mut c,
            &[
                "Ton jeu fait passer des paquets scellés de parties d'autres joueurs, sans pouvoir les lire.",
                "C'est ce qui donne le 256 tick en FPS ; sans assez de joueurs qui relaient, souvent 128.",
                "Ceux à qui ton jeu remet un paquet voient ton adresse IP, jamais ton pseudo.",
                "Qui relaie est servi en premier. Ta box doit ouvrir un port : le jeu le lui demande tout seul.",
            ],
            y,
            ds,
            GREY,
        );
        y += gap;
        // (v449) Plus d'option « Liens directs » pour tout le monde : la liaison directe se
        // règle ami par ami.
        y = notes_lignes(
            &mut c,
            &[
                "Liaison directe : elle se règle ami par ami (clic droit sur un ami, « Liaison directe »).",
                "Ton jeu ne montre ton adresse IP qu'aux amis pour qui tu l'as activée, et qui l'ont activée aussi.",
            ],
            y,
            ds,
            GREY,
        );
        y += gap;
        // (v427) Entre les PC de la maison : par le réseau (par défaut), ou en local.
        let lan = self.options.local_network;
        let label = if lan {
            "PC de la maison : en local"
        } else {
            "PC de la maison : par le réseau"
        };
        // (v495) Il ne compte qu'au prochain lancement : coupé en deux, l'option et ↻.
        let lan_pending = lan != self.lan_at_start;
        let label = if lan_pending {
            format!("{label} (au prochain lancement)")
        } else {
            label.to_string()
        };
        let (flip_lan, restart_lan) = c.button_with_restart(&label, cx, y, bw, true, lan_pending);
        y += 23.0 * s;
        y = notes_lignes(
            &mut c,
            &[
                "Par le réseau : tes PC se joignent comme des joueurs du dehors, sans voir leurs adresses IP.",
                "En local : en direct sur le réseau de ta maison, plus vite ; ils voient leurs adresses locales.",
            ],
            y,
            ds,
            if lan { WHITE } else { GREY },
        );
        y += gap;
        let done_y = if tel { y } else { (c.h * 0.78).max(y) };
        let done = c.button("Terminé", cx, done_y, 200.0, true);
        if tel {
            c.contenu(done_y + 24.0 * s);
        }
        if open_parental {
            self.parental.page = true;
            self.parental.mot = None;
            return;
        }
        // (v495) ↻ : le jeu redémarre pour prendre le réglage « PC de la maison ».
        if restart_lan {
            self.request_restart();
            return;
        }
        // (v427) Passer en local se confirme (ce que ça montre) ; revenir au réseau, non.
        if flip_lan && !lan {
            self.lan_confirm = true;
            return;
        }
        if flip_lan {
            self.options.local_network = false;
            minelib_net::lan::set_enabled(false);
            log::info!("PC de la maison : par le réseau");
        }
        if flip_pass {
            self.options.passeur = Some(!pass);
            minelib_net::fast::set_passeur_allowed(!pass);
        }
        if flip_share {
            self.options.share_netlog = Some(!share);
            minelib_net::netlog::set_share(!share);
        }
        if flip_recv {
            self.options.receive_netlogs = !recv;
            minelib_relay::set_receive_logs(!recv);
        }
        if flip_share
            || flip_recv
            || flip_pass
            || flip_lan
            || done
            || input.pressed(KeyCode::Escape)
        {
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
        }
        if done || input.pressed(KeyCode::Escape) {
            self.screen = Screen::Settings;
        }
    }

    /// (v370) Met en vigueur le palier choisi, borné par le contrôle parental de ce PC.
    fn apply_palier(&mut self) {
        let choisi = parental::Palier::from_nom(&self.options.palier).unwrap_or_default();
        parental::appliquer(choisi, &self.parental.verrous);
    }

    /// (v370) Change le palier choisi (enregistré) et le met en vigueur.
    fn set_palier(&mut self, p: parental::Palier) {
        self.options.palier = p.nom().to_string();
        if let Err(e) = self.options.save(&self.paths.options) {
            log::error!("options : {e:#}");
        }
        self.apply_palier();
        log::info!("contenu du jeu : {} choisi", p.libelle());
    }

    /// (v370) La fenêtre administrateur de Windows a répondu : le verrou relu, et ce qui suit.
    fn parental_answer(&mut self) {
        let Some((ask, rx)) = &self.parental.demande else {
            return;
        };
        let answer = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("la demande s'est arrêtée".into()),
        };
        let ask = ask.clone();
        let p = &mut self.parental;
        p.demande = None;
        p.verrous = parental::lire();
        p.code.clear();
        p.code2.clear();
        // (v382) Le palier qu'un administrateur vient de permettre : choisi tout de suite.
        let mut allowed = None;
        p.mot = Some(match (ask, answer) {
            (parental::Demande::Autoriser { max }, Ok(()))
                if p.verrous.max().is_none_or(|m| m >= max) =>
            {
                allowed = Some(max);
                (
                    format!(
                        "Administrateur reconnu : {} permis sur ce compte Windows.",
                        max.libelle()
                    ),
                    false,
                )
            }
            (parental::Demande::Autoriser { .. }, Ok(())) => (
                "Windows a accepté, mais le jeu ne retrouve pas ce palier dans le registre.".into(),
                true,
            ),
            (parental::Demande::Preuve, Ok(())) => {
                p.ouvert = true;
                p.page = true;
                p.formulaire = true;
                p.max = parental::effectif();
                (
                    "Administrateur reconnu : choisis un nouveau code, ou enlève le contrôle parental."
                        .into(),
                    false,
                )
            }
            (parental::Demande::Poser { .. }, Ok(()))
                if p.verrous.compte.as_ref().is_some_and(|v| v.code.is_some()) =>
            {
                p.formulaire = false;
                (
                    "Code posé : le contenu est borné, et ces paramètres verrouillés.".into(),
                    false,
                )
            }
            (parental::Demande::Poser { .. }, Ok(())) => (
                "Windows a accepté, mais le jeu ne retrouve pas le code dans le registre.".into(),
                true,
            ),
            (parental::Demande::Enlever, Ok(())) => {
                p.formulaire = false;
                ("Contrôle parental enlevé de ce compte.".into(), false)
            }
            (_, Err(e)) => (format!("Rien n'a changé : {e}."), true),
        });
        log::info!(
            "contrôle parental : {}",
            self.parental.mot.as_ref().map_or("", |m| m.0.as_str())
        );
        match allowed {
            Some(t) => self.set_palier(t),
            None => self.apply_palier(),
        }
    }

    /// (v370) Paramètres avancés verrouillés par un code de contrôle parental ou scolaire :
    /// le code, ou (code oublié) la fenêtre administrateur de Windows.
    fn parental_lock_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.8);
        } else {
            c.background();
        }
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        // (v510) Sur téléphone : en haut (la toile défile).
        let tel = menu::telephone();
        let p = &mut self.parental;
        c.text_center(
            "Paramètres avancés",
            if tel { 8.0 * s } else { c.h * 0.18 },
            s * 2.0,
            WHITE,
        );
        let mut y = if tel { 32.0 * s } else { c.h * 0.30 };
        let max = p.verrous.max().unwrap_or_default();
        for line in [
            "Verrouillés par le contrôle parental ou scolaire de ce PC.".to_string(),
            format!("Contenu du jeu permis : {}.", max.libelle()),
        ] {
            c.text_center(&line, y, ds, GREY);
            y += 7.0 * ds;
        }
        y += 18.0 * s;
        let shown = "*".repeat(p.code.len());
        let field = c.text_field("Code", &shown, "le code", cx, y, 160.0, true, time);
        let _ = field;
        if p.demande.is_none() {
            menu::edit_text(&mut p.code, input, 8);
            p.code.retain(|ch| ch.is_ascii_digit());
        }
        y += 30.0 * s;
        let waiting = p.demande.is_some();
        let unlock = c.button("Déverrouiller", cx, y, 240.0, !waiting && !p.code.is_empty());
        y += 24.0 * s;
        let forgot = c.button(
            "Code oublié ? Administrateur de Windows",
            cx,
            y,
            if tel {
                (c.w / s - 16.0).min(340.0)
            } else {
                340.0
            },
            !waiting,
        );
        y += 24.0 * s;
        let back = c.button("Retour", cx, y, 240.0, true);
        y += 30.0 * s;
        if tel {
            c.contenu(y + 12.0 * s);
        }
        if waiting {
            c.text_center(
                "Windows demande un administrateur de ce PC : réponds dans sa fenêtre.",
                y,
                ds,
                GOLD,
            );
        } else if let Some((m, bad)) = &p.mot {
            c.text_center(m, y, ds, if *bad { RED } else { GOLD });
        }
        let enter = input.pressed(KeyCode::Enter) || input.pressed(KeyCode::NumpadEnter);
        if (unlock || (enter && !p.code.is_empty())) && !waiting {
            if time < p.attente {
                p.mot = Some((
                    format!(
                        "Trop d'essais : attends encore {} s.",
                        (p.attente - time).ceil() as u32
                    ),
                    true,
                ));
            } else if p.verrous.accepte(&p.code) {
                p.ouvert = true;
                p.rates = 0;
                p.mot = None;
            } else {
                p.rates += 1;
                p.mot = Some(if p.rates >= 5 {
                    p.rates = 0;
                    p.attente = time + 30.0;
                    ("Code faux. Trop d'essais : attends 30 secondes.".into(), true)
                } else {
                    ("Code faux.".into(), true)
                });
            }
            p.code.clear();
        } else if forgot {
            p.demande = Some((
                parental::Demande::Preuve,
                parental::demander(parental::Demande::Preuve),
            ));
            p.mot = None;
        } else if back || input.pressed(KeyCode::Escape) {
            p.code.clear();
            self.screen = Screen::Settings;
        }
    }

    /// (v370) Contenu du jeu (le palier) et contrôle parental : poser, changer ou enlever le
    /// code (la fenêtre administrateur de Windows).
    fn parental_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        use parental::Palier;
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.8);
        } else {
            c.background();
        }
        let s = c.s;
        let ds = (s / 2.0).floor().max(1.0);
        let cx = c.w / 2.0;
        let p = &mut self.parental;
        c.text_center("Contenu du jeu", c.h * 0.10, s * 2.0, WHITE);
        let mut y = c.h * 0.17;
        let choisi = Palier::from_nom(&self.options.palier).unwrap_or_default();
        let max = p.verrous.max();
        let shown = parental::borne(choisi, &p.verrous);
        let waiting = p.demande.is_some();
        // (v379) Une liste des trois paliers, plus un bouton à cliquer trois fois (« une liste
        // plutôt qu'un bouton à cliquer 3 fois ») : celui en vigueur en surbrillance. (v382)
        // Au-dessus de ce qui est permis : la fenêtre administrateur de Windows le permet à ce
        // compte (`Demande::Autoriser`) ; au-dessus du verrou de la machine (une école) : bloqué.
        let row_w = 340.0 * s;
        let x = cx - row_w / 2.0;
        let mut picked = None;
        let mut ask_admin = None;
        let machine_max = p.verrous.machine.as_ref().map(|v| v.max);
        for tier in Palier::TOUS {
            let school = machine_max.is_some_and(|m| tier > m);
            let above = max.is_some_and(|m| tier > m);
            let title = if school {
                format!("{} (bloqué sur ce PC)", tier.libelle())
            } else if above {
                format!("{} (administrateur)", tier.libelle())
            } else if tier == Palier::default() {
                format!("{} (par défaut)", tier.libelle())
            } else {
                tier.libelle().to_string()
            };
            if c.list_row(x, y, row_w, 23.0 * s, &title, tier.detail(), tier == shown)
                && !school
                && !waiting
            {
                if above {
                    ask_admin = Some(tier);
                } else {
                    picked = Some(tier);
                }
            }
            y += 24.0 * s;
        }
        if p.verrous.standard {
            y += 3.0 * s;
            c.text_center(
                "Compte Windows standard : 18 ans et plus demande un administrateur de ce PC.",
                y,
                ds,
                GREY,
            );
            y += 7.0 * ds;
        }
        y += 12.0 * s;
        c.text_center("Contrôle parental ou scolaire", y, s, WHITE);
        y += 14.0 * s;
        let (mut set, mut change, mut remove) = (false, false, false);
        if let Some(m) = &p.verrous.machine {
            c.text_center(
                &format!(
                    "Posé par l'administrateur de ce PC pour tous ses comptes : au plus {}.",
                    m.max.libelle()
                ),
                y,
                ds,
                GREY,
            );
            y += 7.0 * ds + 4.0 * s;
        }
        if let Some(v) = &p.verrous.compte {
            c.text_center(
                &format!("Actif sur ce compte Windows : au plus {}.", v.max.libelle()),
                y,
                ds,
                GREY,
            );
            y += 7.0 * ds + 6.0 * s;
            change = c.button("Changer le code ou le palier", cx, y, 260.0, !waiting && !p.formulaire);
            y += 24.0 * s;
            remove = c.button("Enlever le contrôle parental", cx, y, 260.0, !waiting);
            y += 24.0 * s;
        } else {
            c.text_center(
                "Aucun code sur ce compte. Un code borne le contenu et verrouille les paramètres avancés.",
                y,
                ds,
                GREY,
            );
            y += 7.0 * ds + 6.0 * s;
            if !p.formulaire {
                set = c.button("Poser un code", cx, y, 260.0, !waiting);
                y += 24.0 * s;
            }
        }
        let mut send = false;
        if p.formulaire {
            // (v379) Le palier le plus haut que permet le code : les trois côte à côte.
            y += 4.0 * s;
            c.text_center("Le code permet au plus :", y, ds, GREY);
            y += 10.0 * ds;
            let cell = 112.0 * s;
            for (i, tier) in Palier::TOUS.into_iter().enumerate() {
                let cell_x = cx - 1.5 * cell + i as f32 * cell;
                if c.list_row(cell_x + s, y, cell - 2.0 * s, 16.0 * s, tier.court(), "", tier == p.max)
                    && !waiting
                {
                    p.max = tier;
                }
            }
            y += 30.0 * s;
            let a = "*".repeat(p.code.len());
            if c.text_field("Code (4 à 8 chiffres)", &a, "", cx, y, 160.0, p.focus == 0, time) {
                p.focus = 0;
            }
            y += 34.0 * s;
            let b = "*".repeat(p.code2.len());
            if c.text_field("Retape le code", &b, "", cx, y, 160.0, p.focus == 1, time) {
                p.focus = 1;
            }
            if input.pressed(KeyCode::Tab) {
                p.focus = 1 - p.focus.min(1);
            }
            if !waiting {
                let field = if p.focus == 0 { &mut p.code } else { &mut p.code2 };
                menu::edit_text(field, input, 8);
                field.retain(|ch| ch.is_ascii_digit());
            }
            y += 28.0 * s;
            let label = if p.verrous.compte.is_some() {
                "Remplacer le code"
            } else {
                "Poser le code"
            };
            send = c.button(label, cx, y, 300.0, !waiting)
                || (!waiting
                    && (input.pressed(KeyCode::Enter) || input.pressed(KeyCode::NumpadEnter)));
            y += 24.0 * s;
        }
        y += 6.0 * s;
        for line in [
            "Poser, changer ou enlever le code : Windows demande un administrateur de ce PC (un enfant",
            "sur un compte standard ne le peut pas). Code oublié : l'administrateur ouvre ces paramètres.",
        ] {
            c.text_center(line, y, ds, GREY);
            y += 7.0 * ds;
        }
        y += 8.0 * s;
        if waiting {
            c.text_center(
                "Windows demande un administrateur de ce PC : réponds dans sa fenêtre.",
                y,
                ds,
                GOLD,
            );
        } else if let Some((m, bad)) = &p.mot {
            c.text_center(m, y, ds, if *bad { RED } else { GOLD });
        }
        y += 14.0 * s;
        // (v382, 29/11, 4 h 09) « État du contrôle parental : activé (en vert) / désactivé (en
        // rouge) », centré dans la place libre au-dessus de « Retour ». Activé : un code sur ce
        // compte Windows ou le verrou de ce PC (`Verrous::actif`) ; ce qu'un administrateur a
        // seulement permis à un compte standard, sans code, ne l'active pas. Quand le formulaire
        // du code remplit la page (petit écran), la ligne attend qu'il se ferme.
        let back_y = (c.h * 0.88).max(y);
        if back_y - y >= 14.0 * s {
            // Un vrai vert et un vrai rouge à l'écran (les couleurs de l'interface sont
            // linéaires : `RED` y paraît rose).
            const VERT: [f32; 4] = [0.05, 0.9, 0.06, 1.0];
            const ROUGE: [f32; 4] = [1.0, 0.04, 0.035, 1.0];
            let (word, color) = if p.verrous.actif() {
                ("activé", VERT)
            } else {
                ("désactivé", ROUGE)
            };
            let label = "État du contrôle parental : ";
            let lw = Ui::text_width(label, s);
            let x0 = ((c.w - lw - Ui::text_width(word, s)) / 2.0).floor();
            let state_y = ((y + back_y) / 2.0 - 4.0 * s).floor();
            c.ui.text(x0, state_y, s, WHITE, label);
            c.ui.text(x0 + lw, state_y, s, color, word);
        }
        let back = c.button("Retour", cx, back_y, 200.0, !waiting);
        if let Some(next) = ask_admin {
            // (v382) L'administrateur de Windows permet ce palier à ce compte : sa fenêtre est la
            // vérification (pas de question d'âge en plus).
            let ask = parental::Demande::Autoriser { max: next };
            p.demande = Some((ask.clone(), parental::demander(ask)));
            p.mot = None;
        } else if let Some(next) = picked.filter(|&t| t != shown) {
            // (v382) Tout public ⇄ 12 ans : tout de suite, dans les deux sens (« sans privilège
            // tant que le code n'a pas été défini » ; avec un code, cette page le demande déjà).
            // Monter à 18 ans se confirme (son âge).
            if next > shown && next >= Palier::DixHuit {
                p.age = Some(next);
            } else {
                self.set_palier(next);
            }
        } else if set || change {
            p.formulaire = true;
            p.focus = 0;
            p.max = shown;
            p.code.clear();
            p.code2.clear();
            p.mot = None;
        } else if remove {
            p.demande = Some((
                parental::Demande::Enlever,
                parental::demander(parental::Demande::Enlever),
            ));
            p.mot = None;
        } else if send {
            if !parental::code_valide(&p.code) {
                p.mot = Some(("Le code fait de 4 à 8 chiffres.".into(), true));
            } else if p.code != p.code2 {
                p.mot = Some(("Les deux codes ne sont pas les mêmes.".into(), true));
                p.code2.clear();
                p.focus = 1;
            } else {
                let ask = parental::Demande::Poser {
                    max: p.max,
                    garde: parental::hacher(&p.code),
                };
                p.demande = Some((ask.clone(), parental::demander(ask)));
                p.mot = None;
            }
        } else if (back || input.pressed(KeyCode::Escape)) && !waiting {
            p.page = false;
            p.formulaire = false;
            p.code.clear();
            p.code2.clear();
            p.mot = None;
        }
    }

    /// (v370) Monter le contenu du jeu à un palier d'âge : ce qu'il ouvre, et l'âge à confirmer.
    fn age_confirm_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        use parental::Palier;
        let Some(want) = self.parental.age else {
            return;
        };
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.85);
        } else {
            c.background();
        }
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        // (v510) Sur téléphone : en haut, les explications coupées en lignes.
        let tel = menu::telephone();
        c.text_center(
            &format!("Contenu « {} » ?", want.libelle()),
            if tel { 8.0 * s } else { c.h * 0.22 },
            s * 2.0,
            WHITE,
        );
        let mut y = if tel { 32.0 * s } else { c.h * 0.34 };
        let lines: &[&str] = if want == Palier::DixHuit {
            &[
                "L'Évidé, qui mange la chair jusqu'aux organes ; le sang ; les morts qui fondent en sang ;",
                "les écrans sur le web ouvert (sauf les interdits), YouTube sans mode restreint, un compte Google.",
                "Et tout ce que permettent les 12 ans et plus (le mode FPS).",
            ]
        } else {
            &[
                "Le mode FPS : des armes contre d'autres joueurs, sans sang ;",
                "sur les écrans, la connexion à un compte Google (YouTube en mode restreint).",
            ]
        };
        y = notes_lignes(&mut c, lines, y, ds, GREY);
        y += 6.0 * s;
        c.text_center(
            &format!("Ce contenu est réservé aux {} ans et plus.", want.age()),
            y,
            ds,
            WHITE,
        );
        y += if tel { 16.0 * s } else { 22.0 * s };
        let yes = c.button(
            &format!("Oui, j'ai {} ans ou plus", want.age()),
            cx,
            y,
            240.0,
            true,
        );
        let no = c.button("Non", cx, y + 24.0 * s, 240.0, true);
        if tel {
            c.contenu(y + 48.0 * s);
        }
        if yes {
            self.parental.age = None;
            self.set_palier(want);
        } else if no || input.pressed(KeyCode::Escape) {
            self.parental.age = None;
        }
    }

    /// (v495) Premier lancement : « demande l'âge en chiffres (18 (ans)) de l'utilisateur à sa
    /// première connexion pour que ça choisisse automatiquement le contenu du jeu » (Viendax).
    /// L'âge tapé choisit le palier (`Palier::pour_age`) ; il n'est gardé nulle part (seulement
    /// le palier, dans les options). 18 ans et plus : choisi tout de suite si ce compte Windows
    /// le permet (l'âge tapé vaut la confirmation de « Contenu du jeu ») ; sinon 12 ans, et le
    /// mot dit qu'un administrateur doit le permettre. Un contrôle parental borne toujours le
    /// palier.
    fn age_ask_screen(&mut self, input: &Input, size: (u32, u32)) {
        use parental::Palier;
        for ch in input.text.chars() {
            if ch.is_ascii_digit() && self.age_text.len() < 3 {
                self.age_text.push(ch);
            }
        }
        if input.pressed(KeyCode::Backspace) {
            self.age_text.pop();
        }
        let age = self
            .age_text
            .parse::<u32>()
            .ok()
            .filter(|a| (1..=120).contains(a));
        let time = self.time;
        let mut c = Ctx::new(&mut self.ui, input, size);
        c.background();
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        // (v510) Sur téléphone : en haut, « Valider » à côté du champ (le clavier à l'écran
        // cache le bas), les explications dessous, coupées en lignes.
        let tel = menu::telephone();
        c.text_center(
            "Bienvenue dans Minelib",
            if tel { 8.0 * s } else { c.h * 0.18 },
            s * 2.0,
            WHITE,
        );
        let mut y = if tel { 32.0 * s } else { c.h * 0.30 };
        c.text_center("Quel âge as-tu ?", y, s, WHITE);
        y += 16.0 * s;
        // Le champ, puis « ans » à sa droite.
        let field_w = 44.0;
        let fx = if tel { cx - 66.0 * s } else { cx };
        c.text_field("", &self.age_text, "", fx, y, field_w, true, time);
        c.ui.text(fx + (field_w / 2.0 + 4.0) * s, y + 6.0 * s, s, WHITE, "ans");
        let ok_tel = tel && c.button("Valider", cx + 62.0 * s, y, 110.0, age.is_some());
        y += 30.0 * s;
        let tier = age.map(Palier::pour_age);
        let note = match tier {
            Some(t) => format!("Contenu du jeu : {}.", t.libelle()),
            None => "Tape ton âge en chiffres.".to_string(),
        };
        let lignes = [
            "Tout public avant 12 ans ; 12 ans et plus (le mode FPS, sans sang) ; 18 ans et plus (tout).",
            "Ton âge n'est gardé nulle part. Le contenu se change dans Paramètres → Paramètres avancés → Contenu du jeu.",
        ];
        if tel {
            for t in std::iter::once(note.as_str()).chain(lignes) {
                y += c.text_center_wrapped(t, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds + 3.0 * s;
            }
            c.contenu(y);
        } else {
            c.text_center(&note, y, ds, GREY);
            y += 9.0 * ds;
            for t in lignes {
                c.text_center(t, y, ds, GREY);
                y += 9.0 * ds;
            }
            y += 14.0 * s;
        }
        let enter = input.pressed(KeyCode::Enter) || input.pressed(KeyCode::NumpadEnter);
        let ok = if tel {
            ok_tel || (enter && age.is_some())
        } else {
            c.button("Valider", cx, y, 160.0, age.is_some()) || (enter && age.is_some())
        };
        let Some(tier) = tier.filter(|_| ok) else {
            return;
        };
        let permis = self.parental.verrous.max().is_none_or(|m| m >= tier);
        let chosen = if tier == Palier::DixHuit && !permis {
            Palier::Douze
        } else {
            tier
        };
        self.ask_age = false;
        self.age_text.clear();
        self.set_palier(chosen);
        log::info!(
            "premier lancement : contenu du jeu choisi d'après l'âge tapé ({})",
            chosen.libelle()
        );
        if chosen != tier {
            self.notify(parental::refus("18 ans et plus", Palier::DixHuit));
        }
    }

    /// (v449) Liaison directe ami par ami : la question, pour l'ami `direct_ask`. Ce qu'elle
    /// montre, puis « Autoriser » ou « Non » (Échap aussi). Rien ne change sans « Autoriser ».
    fn direct_ask_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        let Some(ami) = self.direct_ask.clone() else {
            return;
        };
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.8);
        } else {
            c.background();
        }
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        // (v510) Sur téléphone : en haut, les explications coupées en lignes.
        let tel = menu::telephone();
        let titre = format!("Autoriser la liaison directe avec {ami} ?");
        c.text_center(
            &titre,
            if tel { 8.0 * s } else { c.h * 0.22 },
            s * 2.0,
            WHITE,
        );
        let mut y = if tel { 32.0 * s } else { c.h * 0.34 };
        y = notes_lignes(
            &mut c,
            &[
                "Vos deux jeux se parleront sans intermédiaire : 256 mises à jour par seconde au lieu",
                "de 128 quand vous jouez ensemble, et un monde reçu plus vite.",
                "En échange, chacun de vous peut connaître l'adresse IP de l'autre : elle dit à peu près",
                "où tu habites (ville, fournisseur d'accès), et permet de viser ta connexion.",
                "Le lien ne s'ouvre que si vous l'autorisez tous les deux. Personne d'autre ne voit rien.",
                "Tu peux couper ça quand tu veux : clic droit sur cet ami.",
            ],
            y,
            ds,
            GREY,
        );
        y += if tel { 10.0 * s } else { 20.0 * s };
        let yes = c.button("Autoriser", cx, y, 240.0, true);
        let no = c.button("Non", cx, y + 24.0 * s, 240.0, true);
        if tel {
            c.contenu(y + 48.0 * s);
        }
        if yes {
            self.accounts.set_direct_choice(&ami, true);
            self.friends_note = Some((
                format!(
                    "Liaison directe autorisée avec {ami}. Elle s'ouvre au menu (hors lobby et \
                     hors partie), s'il l'autorise aussi."
                ),
                self.time,
            ));
            self.direct_ask = None;
        } else if no || input.pressed(KeyCode::Escape) {
            self.direct_ask = None;
        }
    }

    /// (v427) Confirmation du mode local (PC de la maison en direct) : ce qu'il montre, puis
    /// « Passer en local » ou « Annuler » (Échap aussi). Rien ne change sans « Passer en
    /// local ».
    fn lan_confirm_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.8);
        } else {
            c.background();
        }
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        // (v510) Sur téléphone : en haut, les explications coupées en lignes.
        let tel = menu::telephone();
        c.text_center(
            "Passer en local ?",
            if tel { 8.0 * s } else { c.h * 0.22 },
            s * 2.0,
            WHITE,
        );
        let mut y = if tel { 32.0 * s } else { c.h * 0.34 };
        y = notes_lignes(
            &mut c,
            &[
                "Les jeux de tes PC se trouveront et se joindront en direct sur le réseau de ta maison :",
                "c'est plus rapide, mais chacun verra l'adresse IP locale des autres (192.168…), et tout",
                "appareil branché sur ce réseau (invités compris) verra qu'un relais du jeu tourne ici.",
                "Les joueurs du dehors n'en voient rien de plus. À choisir sur chacun de tes PC.",
                "Pris en compte au prochain lancement ; tu peux revenir à « par le réseau » ici.",
            ],
            y,
            ds,
            GREY,
        );
        y += if tel { 10.0 * s } else { 20.0 * s };
        let yes = c.button("Passer en local", cx, y, 240.0, true);
        let no = c.button("Annuler", cx, y + 24.0 * s, 240.0, true);
        if tel {
            c.contenu(y + 48.0 * s);
        }
        if yes {
            self.options.local_network = true;
            minelib_net::lan::set_enabled(true);
            log::info!("PC de la maison : en local");
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
            self.lan_confirm = false;
        } else if no || input.pressed(KeyCode::Escape) {
            self.lan_confirm = false;
        }
    }

    /// Paramètres → Son. En haut, deux listes : la sortie son et le micro (« Périphérique
    /// par défaut » d'abord, puis ceux du système). Sous la sortie, le volume du jeu ; sous
    /// le micro, son volume. En dessous, le volume des écrans vidéo et, à sa droite, celui
    /// du tchat vocal entrant.
    /// (v445) Le casque Bluetooth repris (`casque`) : liaison coupée puis refaite, sur un fil à
    /// part. Rien si une reprise est déjà en cours.
    fn bt_reclaim(&mut self) {
        if self.bt_job.is_none() {
            self.bt_note = Some("Reprise du casque en cours…".to_string());
            self.bt_job = Some(casque::reclaim(self.options.audio_out.clone()));
        }
    }

    /// (v445) Ce qu'a donné la reprise du casque, quand elle a fini.
    fn bt_poll(&mut self) {
        let Some(rx) = &self.bt_job else {
            return;
        };
        match rx.try_recv() {
            Ok(r) => {
                self.bt_note = Some(r.note());
                self.bt_job = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.bt_job = None,
        }
    }

    fn sound_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        // (v215) Listes tenues à jour en arrière-plan (un casque branché apparaît), sans
        // jamais faire attendre l'écran.
        if self.time - self.sound_scan_at > 2.0 {
            self.sound_scan.refresh();
            self.sound_scan_at = self.time;
        }
        self.sound_devices = self.sound_scan.get();
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.7);
        } else {
            c.background();
        }
        let s = c.s;
        // (v510) Sur téléphone : une colonne qui défile avec la toile (la sortie, puis le
        // micro, en entier, des lignes plus hautes sous le doigt ; un réglage par ligne).
        let tel = menu::telephone();
        c.text_center(
            "Son",
            if tel { 8.0 * s } else { c.h * 0.08 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let bw = if tel {
            (c.w / s - 16.0).min(300.0)
        } else {
            200.0
        };
        // Deux colonnes de 200 (pixels de texture), 10 d'écart.
        let col = if tel {
            [cx, cx]
        } else {
            [cx - 105.0 * s, cx + 105.0 * s]
        };
        let list_w = bw * s;
        let row_h = if tel { 20.0 * s } else { 13.0 * s };
        let top = if tel { 46.0 * s } else { c.h * 0.08 + 30.0 * s };
        let mut ty = top;
        let mut chosen: [Option<String>; 2] = [None, None];
        for k in 0..2 {
            let (title, devices, current) = if k == 0 {
                (
                    "Sortie (haut-parleurs, casque)",
                    &self.sound_devices.0,
                    &self.options.audio_out,
                )
            } else {
                (
                    "Entrée (micro)",
                    &self.sound_devices.1,
                    &self.options.audio_in,
                )
            };
            // « Périphérique par défaut » (nom vide), puis ceux du système.
            let names: Vec<&str> = std::iter::once("")
                .chain(devices.iter().map(String::as_str))
                .collect();
            let rows_shown = if tel { names.len().min(8) } else { 5 };
            let list_h = row_h * rows_shown as f32 + 4.0 * s;
            let top = if tel { ty } else { top };
            ty += list_h + 24.0 * s;
            let x = col[k] - list_w / 2.0;
            let title = crate::menu::fit(title, list_w, s);
            c.ui.text(x, top - 11.0 * s, s, GREY, title);
            c.frame(x, top, list_w, list_h);
            let inner_w = list_w - c.bar_w() - 6.0 * s;
            let over = c.hovered(x, top, list_w, list_h);
            Ctx::wheel(
                input,
                over,
                names.len(),
                rows_shown,
                row_h,
                &mut self.sound_scroll[k],
            );
            for (i, name) in names
                .iter()
                .enumerate()
                .skip(self.sound_scroll[k])
                .take(rows_shown)
            {
                let ry = top + 2.0 * s + (i - self.sound_scroll[k]) as f32 * row_h;
                let rx = x + 2.0 * s;
                let selected = *name == current.as_str();
                let hover = c.hovered(rx, ry, inner_w, row_h);
                if selected {
                    c.ui.rect(rx, ry, inner_w, row_h, [0.85, 0.85, 0.9, 0.25]);
                } else if hover {
                    c.ui.rect(rx, ry, inner_w, row_h, [1.0, 1.0, 1.0, 0.08]);
                }
                let label = if name.is_empty() {
                    "Périphérique par défaut".to_string()
                } else {
                    name.to_string()
                };
                let color = if selected { GOLD } else { WHITE };
                let text = crate::menu::fit(&label, inner_w - 6.0 * s, s);
                c.ui.text(rx + 3.0 * s, ry + (row_h - 8.0 * s) / 2.0, s, color, text);
                // (v495) Au relâcher, sur la même ligne (règle des boutons).
                if hover && c.clicked(rx, ry, inner_w, row_h) && !selected {
                    chosen[k] = Some(name.to_string());
                }
            }
            let bx = x + list_w - c.bar_w() - 2.0 * s;
            let mut drag = self.sound_drag[k];
            c.scrollbar(
                bx,
                top + 2.0 * s,
                list_h - 4.0 * s,
                names.len(),
                rows_shown,
                &mut self.sound_scroll[k],
                &mut drag,
            );
            self.sound_drag[k] = drag;
        }
        // Sous la sortie : le volume du jeu ; sous l'entrée : celui du micro. (v510) Sur
        // téléphone, un par ligne : jeu, micro, écrans, tchat vocal, météo.
        let y = if tel {
            ty - 14.0 * s
        } else {
            top + row_h * 5.0 + 4.0 * s + 10.0 * s
        };
        let (ym, y2, yv, y3) = if tel {
            (y + 26.0 * s, y + 52.0 * s, y + 78.0 * s, y + 104.0 * s)
        } else {
            (y, y + 30.0 * s, y + 30.0 * s, y + 60.0 * s)
        };
        let vol = self.options.volume;
        let label = format!("Volume du jeu : {} %", (vol * 100.0).round());
        let game_vol = c.slider(7, &mut self.slider_drag, &label, vol, col[0], y, bw);
        let mic = self.options.volume_mic;
        let label = format!("Volume du micro : {} %", (mic * 100.0).round());
        let mic_vol = c.slider(20, &mut self.slider_drag, &label, mic / 2.0, col[1], ym, bw);
        // En dessous : les écrans vidéo, et à droite le tchat vocal entrant.
        let scr = self.options.volume_screens;
        let label = format!("Volume des écrans : {} %", (scr * 100.0).round());
        let screens_vol = c.slider(21, &mut self.slider_drag, &label, scr, col[0], y2, bw);
        let vc = self.options.volume_voice;
        let label = format!("Tchat vocal entrant : {} %", (vc * 100.0).round());
        let voice_vol = c.slider(22, &mut self.slider_drag, &label, vc / 2.0, col[1], yv, bw);
        // (v234) En dessous, à gauche : la météo (pluie et tonnerre).
        let wv = self.options.volume_weather;
        let label = format!("Volume de la météo : {} %", (wv * 100.0).round());
        let weather_vol = c.slider(23, &mut self.slider_drag, &label, wv, col[0], y3, bw);
        // (v445) À droite : le casque Bluetooth relié à deux appareils (`casque`). (v510)
        // Windows seulement : pas sur téléphone.
        let mut bt_click = false;
        if !tel {
            let bt_label = format!(
                "Casque Bluetooth prioritaire : {}",
                if self.options.bt_first { "oui" } else { "non" }
            );
            bt_click = c.button(&bt_label, col[1], y3, 200.0, cfg!(windows));
            let bt_text = self.bt_note.clone().unwrap_or_else(|| {
                "Oui : au lancement, le son du PC passe avant celui de l'autre appareil."
                    .to_string()
            });
            let small = (s / 2.0).floor().max(1.0);
            let bt_text = crate::menu::fit(&bt_text, list_w, small);
            let tw = Ui::text_width(&bt_text, small);
            c.ui.text(col[1] - tw / 2.0, y3 + 21.0 * s, small, GREY, bt_text);
        }
        // (v179) En dessous : couper le son des écrans quand on ouvre le menu du jeu.
        let y3 = if tel { y3 + 26.0 * s } else { y3 + 30.0 * s };
        let ds = c.ds();
        let mute_label = format!(
            "Couper le son des écrans dans le menu : {}",
            if self.options.mute_screens_menu {
                "oui"
            } else {
                "non"
            }
        );
        let mute_click = c.button(&mute_label, cx, y3, if tel { bw } else { 410.0 }, true);
        let note =
            "Oui : en solo, les vidéos se mettent en pause ; en ligne, le son est coupé tant \
                    que le menu est ouvert.";
        // (v355) En dessous : les bruitages du jeu quand sa fenêtre n'est plus au premier plan.
        let y4 = if tel {
            let n = c.text_center_wrapped(note, y3 + 23.0 * s, ds, 10.0 * ds, GREY);
            y3 + 23.0 * s + n as f32 * 10.0 * ds + 6.0 * s
        } else {
            c.text_center(note, y3 + 24.0 * s, ds, GREY);
            y3 + 50.0 * s
        };
        let bg_label = format!(
            "Couper les bruitages en arrière-plan : {}",
            if self.options.mute_background {
                "oui"
            } else {
                "non"
            }
        );
        let bg_click = c.button(&bg_label, cx, y4, if tel { bw } else { 410.0 }, true);
        let note = "Oui : une autre fenêtre au premier plan, les bruitages du jeu se taisent (pas \
                    le tchat vocal ni les écrans).";
        let done_y = if tel {
            let n = c.text_center_wrapped(note, y4 + 23.0 * s, ds, 10.0 * ds, GREY);
            y4 + 23.0 * s + n as f32 * 10.0 * ds + 6.0 * s
        } else {
            c.text_center(note, y4 + 24.0 * s, ds, GREY);
            (y4 + 40.0 * s).max(c.h * 0.84)
        };
        let done = c.button("Terminé", cx, done_y, 200.0, true);
        if tel {
            c.contenu(done_y + 24.0 * s);
        }
        if mute_click {
            self.options.mute_screens_menu = !self.options.mute_screens_menu;
        }
        if bg_click {
            self.options.mute_background = !self.options.mute_background;
            crate::audio::set_mute_background(self.options.mute_background);
        }
        // (v445) Mis à oui : le casque est repris tout de suite (puis à chaque lancement).
        if bt_click {
            self.options.bt_first = !self.options.bt_first;
            if self.options.bt_first {
                self.bt_reclaim();
            } else if self.bt_job.is_none() {
                self.bt_note = None;
            }
        }
        if let Some(name) = chosen[0].take() {
            crate::audio::set_output(&name);
            self.options.audio_out = name;
            crate::audio::play(crate::audio::Sfx::Dry, 0.0, 1.0);
        }
        if let Some(name) = chosen[1].take() {
            crate::voice::set_input(&name);
            self.options.audio_in = name;
        }
        if let Some(f) = game_vol {
            let v = (f * 20.0).round() / 20.0;
            if v != self.options.volume {
                self.options.volume = v;
                if let Some(sess) = &mut self.session {
                    sess.volume = v;
                }
                // (v215) Tout de suite, sons en cours compris.
                crate::audio::set_master(v);
                crate::audio::play(crate::audio::Sfx::Dry, 0.0, 1.0);
            }
        }
        if let Some(f) = mic_vol {
            let v = (f * 2.0 * 20.0).round() / 20.0;
            if v != self.options.volume_mic {
                self.options.volume_mic = v;
                crate::voice::set_mic_gain(v);
            }
        }
        if let Some(f) = screens_vol {
            let v = (f * 20.0).round() / 20.0;
            if v != self.options.volume_screens {
                self.options.volume_screens = v;
                if let Some(sess) = &mut self.session {
                    sess.set_screens_volume(v);
                }
            }
        }
        if let Some(f) = weather_vol {
            let v = (f * 20.0).round() / 20.0;
            if v != self.options.volume_weather {
                self.options.volume_weather = v;
                // Tout de suite, la pluie en cours comprise.
                crate::audio::set_weather_volume(v);
            }
        }
        if let Some(f) = voice_vol {
            let v = (f * 2.0 * 20.0).round() / 20.0;
            if v != self.options.volume_voice {
                self.options.volume_voice = v;
                if let Some(sess) = &mut self.session {
                    sess.voice_volume = v;
                }
            }
        }
        if done || input.pressed(KeyCode::Escape) {
            self.slider_drag = None;
            self.sound_drag = [false; 2];
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
            self.screen = Screen::Settings;
        }
    }

    /// Réglage des commandes : sensibilité de la souris (valeurs Counter-Strike), par curseur
    /// ou en tapant la valeur dans le champ à droite.
    fn controls_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        let time = self.time;
        // (v499) La manette branchée (sa famille, son nom), et ce dont on se sert en ce moment.
        let pad = input.pad.as_ref().map(|p| (p.kind, p.name.clone()));
        let en_ce_moment = if self.manette.vue() {
            "la manette"
        } else if minelib_platform::MOBILE || self.session.as_ref().is_some_and(|s| s.au_doigt()) {
            "l'écran tactile"
        } else {
            "le clavier et la souris"
        };
        // Sensibilité de l'onglet affiché : construction ou FPS, chacune à part.
        let fps_sens = self.keys_tab_fps;
        let mut sens = if fps_sens {
            self.options.sensitivity_fps
        } else {
            self.options.sensitivity
        };
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.7);
        } else {
            c.background();
        }
        let s = c.s;
        // (v510) Sur téléphone : une colonne qui défile avec la toile ; les façons de jouer en
        // deux lignes, les onglets l'un sous l'autre, chaque liste en entier.
        let tel = menu::telephone();
        let bw = if tel {
            (c.w / s - 16.0).min(300.0)
        } else {
            300.0
        };
        c.text_center(
            "Régler les commandes",
            if tel { 8.0 * s } else { c.h * 0.04 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        // (v499) La façon de jouer, tout en haut (« une option pour pouvoir désactiver que le jeu
        // change de mode clavier-souris / manette automatiquement, peu importe le device, et
        // qu'on puisse facilement le choisir ») : quatre boutons, celui qui vaut souligné.
        // (Une lettre fait 8 unités de large : les boutons ont la largeur de leur nom.)
        let mut y_a = if tel { 30.0 * s } else { c.h * 0.04 + 21.0 * s };
        if tel {
            c.text_center("Façon de jouer :", y_a, s, WHITE);
            y_a += 12.0 * s;
        } else {
            c.ui.text(cx - 250.0 * s, y_a + 6.0 * s, s, WHITE, "Façon de jouer :");
        }
        let style = self.options.play_style;
        let mut x = cx - 116.0 * s;
        let demi = (bw - 4.0) / 2.0;
        for (i, (p, w)) in minelib_assets::PlayStyle::ALL
            .into_iter()
            .zip([100.0, 124.0, 68.0, 68.0])
            .enumerate()
        {
            // (v510) Sur téléphone : deux par ligne.
            let (bx, by, w) = if tel {
                let col = (i % 2) as f32 * 2.0 - 1.0;
                (
                    cx + col * (demi / 2.0 + 2.0) * s,
                    y_a + (i / 2) as f32 * 24.0 * s,
                    demi,
                )
            } else {
                (x + w * s / 2.0, y_a, w)
            };
            if tab_button(&mut c, p.label(), bx, by, w, p == style) && p != style {
                self.options.play_style = p;
                // Ses réglages se montrent.
                if let Some(o) = manette::Onglet::de(p) {
                    self.keys_device = o;
                    self.keys_scroll = 0;
                    self.binding = None;
                    self.sens_focus = false;
                }
            }
            x += (w + 2.0) * s;
        }
        let style = self.options.play_style;
        let dit = match style {
            minelib_assets::PlayStyle::Auto => {
                format!("Le jeu suit ce que tu touches. En ce moment : {en_ce_moment}.")
            }
            minelib_assets::PlayStyle::Keyboard => {
                "Seuls le clavier et la souris jouent ; les menus marchent avec tout.".to_string()
            }
            minelib_assets::PlayStyle::Pad if pad.is_none() => {
                "Aucune manette branchée : automatique en attendant.".to_string()
            }
            minelib_assets::PlayStyle::Pad => {
                "Seule la manette joue ; les menus marchent avec tout.".to_string()
            }
            minelib_assets::PlayStyle::Touch => {
                "Seul l'écran tactile joue ; les menus marchent avec tout.".to_string()
            }
        };
        let ds = c.ds();
        let tab_y = if tel {
            let y = y_a + 50.0 * s;
            y + c.text_center_wrapped(&dit, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds + 6.0 * s
        } else {
            text_fit_center(&mut c, &dit, y_a + 24.0 * s, GREY);
            y_a + 38.0 * s
        };
        // Deux rangées d'onglets en une : à gauche l'appareil qu'on règle, à droite le mode
        // (construction ou FPS : chacun a ses commandes). (v510) Sur téléphone : l'une sous
        // l'autre, à la largeur de la colonne.
        let mut x = if tel {
            cx - bw / 2.0 * s
        } else {
            cx - 226.0 * s
        };
        let largeurs = if tel {
            [bw * 0.44 - 2.0, bw * 0.28 - 2.0, bw * 0.28 - 2.0]
        } else {
            [124.0, 68.0, 68.0]
        };
        for (o, w) in manette::Onglet::ALL.into_iter().zip(largeurs) {
            if tab_button(
                &mut c,
                o.label(),
                x + w * s / 2.0,
                tab_y,
                w,
                o == self.keys_device,
            ) && o != self.keys_device
            {
                self.keys_device = o;
                self.keys_scroll = 0;
                self.binding = None;
                self.sens_focus = false;
            }
            x += (w + 2.0) * s;
        }
        let fps_tab = self.keys_tab_fps;
        // (v510) Sur téléphone : le mode sur la ligne d'en dessous.
        let (mode_y, cons_x, cons_w, fps_x, fps_w) = if tel {
            let (a, b) = (bw * 0.6 - 2.0, bw * 0.4 - 2.0);
            let x0 = cx - bw / 2.0 * s;
            (
                tab_y + 24.0 * s,
                x0 + a / 2.0 * s,
                a,
                x0 + (a + 4.0 + b / 2.0) * s,
                b,
            )
        } else {
            (tab_y, cx + 126.0 * s, 108.0, cx + 204.0 * s, 44.0)
        };
        if tab_button(&mut c, "Construction", cons_x, mode_y, cons_w, !fps_tab) && fps_tab {
            self.keys_tab_fps = false;
            self.keys_scroll = 0;
            self.binding = None;
            self.sens_text = format_sens(self.options.sensitivity);
            self.sens_focus = false;
        }
        if tab_button(&mut c, "FPS", fps_x, mode_y, fps_w, fps_tab) && !fps_tab {
            self.keys_tab_fps = true;
            self.options.fps_keys_seen = true;
            self.keys_scroll = 0;
            self.binding = None;
            self.sens_text = format_sens(self.options.sensitivity_fps);
            self.sens_focus = false;
        }
        // « Une pastille rouge sur les config du FPS tant qu'on ne les a pas ouvertes, pour
        // qu'on voie bien qu'il y a deux menus. »
        if !self.options.fps_keys_seen {
            tactile::disque(
                c.ui,
                (fps_x + (fps_w / 2.0 - 1.0) * s, mode_y + 1.0 * s),
                3.5 * s,
                [0.95, 0.16, 0.14, 1.0],
            );
        }
        let y = mode_y + 26.0 * s;
        // (v499) La manette et le tactile : leurs réglages, et ce que fait chaque bouton ou
        // chaque geste dans le mode choisi.
        if self.keys_device != manette::Onglet::Clavier {
            let fps = self.keys_tab_fps;
            let mut done_y = c.h * 0.91;
            let mut liste: Vec<(String, &str)> = Vec::new();
            // (v520) Le travail de chaque ligne de la manette qu'on peut donner à un autre bouton.
            let mut travaux: Vec<Option<minelib_platform::PadButton>> = Vec::new();
            let mut carte = manette::Carte(if fps {
                self.options.pad_map_fps
            } else {
                self.options.pad_map_build
            });
            // (v520) Échap (ou B, Menu) a servi à la manette réglée : la page reste.
            let mut echap_pris = false;
            // Le haut de la liste (sous les réglages de l'appareil).
            let mut top;
            // Largeur de la colonne des noms, nombre de colonnes, ligne du bas.
            let (nom_w, colonnes);
            let pied;
            if self.keys_device == manette::Onglet::Manette {
                // La vitesse de la vue (0,2 à 3) et haut-bas inversés.
                let (lo, hi) = (0.2f32, 3.0f32);
                let v = self.options.pad_sensitivity.clamp(lo, hi);
                let label = format!("Vitesse de la vue : x{v:.1}");
                let (sx, sw, iy) = if tel {
                    (cx, bw, y + 24.0 * s)
                } else {
                    (cx - 114.0 * s, 212.0, y)
                };
                if let Some(f) = c.slider(
                    4,
                    &mut self.slider_drag,
                    &label,
                    (v - lo) / (hi - lo),
                    sx,
                    y,
                    sw,
                ) {
                    self.options.pad_sensitivity = ((lo + f * (hi - lo)) * 10.0).round() / 10.0;
                }
                let inverse = format!(
                    "Haut et bas inversés : {}",
                    if self.options.pad_invert_y {
                        "oui"
                    } else {
                        "non"
                    }
                );
                let (ix, iw) = if tel {
                    (cx, bw)
                } else {
                    (cx + 108.0 * s, 228.0)
                };
                if c.button(&inverse, ix, iy, iw, true) {
                    self.options.pad_invert_y = !self.options.pad_invert_y;
                }
                // (v517) En FPS : l'aide à la visée (la même au doigt et à la manette), une
                // ligne de plus.
                let aide_y = if tel { iy + 24.0 * s } else { y + 25.0 * s };
                let decale = if fps {
                    if aide_visee_bouton(
                        &mut c,
                        &mut self.options,
                        cx,
                        aide_y,
                        if tel { bw } else { 228.0 },
                    ) {
                        if let Some(sess) = &mut self.session {
                            sess.aim_assist = self.options.aim_assist;
                        }
                    }
                    24.0 * s
                } else {
                    0.0
                };
                let (etat, couleur) = match &pad {
                    Some((kind, name)) => (
                        format!("Manette branchée : {name} ({})", kind.label()),
                        WHITE,
                    ),
                    // (v502) Sur Android, une manette n'est vue qu'à son premier bouton.
                    None if cfg!(target_os = "android") => (
                        "Aucune manette vue : appuie sur un bouton de ta manette (Bluetooth ou USB)."
                            .to_string(),
                        GREY,
                    ),
                    None if minelib_platform::MOBILE => (
                        "Aucune manette vue (sur iPhone : dans une prochaine version)."
                            .to_string(),
                        GREY,
                    ),
                    None => (
                        "Aucune manette branchée (Xbox, PlayStation, Switch… : USB ou Bluetooth)."
                            .to_string(),
                        GREY,
                    ),
                };
                if tel {
                    let ey = iy + 25.0 * s + decale;
                    let n = c.text_center_wrapped(&etat, ey, ds, 10.0 * ds, couleur);
                    top = ey + n as f32 * 10.0 * ds + 6.0 * s;
                } else {
                    text_fit_center(&mut c, &etat, y + 25.0 * s + decale, couleur);
                    top = y + 39.0 * s + decale;
                }
                let kind = pad.as_ref().map_or_else(Default::default, |(k, _)| *k);
                // (v520) Changer les boutons : une ligne touchée attend le prochain bouton pressé
                // sur la manette, qui prend son travail (celui qui l'avait prend le sien) ; Échap
                // au clavier : rien. Un bouton de base pour tout remettre.
                if self.pad_binding.is_some_and(|(f, _)| f != fps) {
                    self.pad_binding = None;
                }
                if let Some((_, travail)) = self.pad_binding {
                    if let Some(b) = input.pad.as_ref().and_then(|p| p.first_pressed()) {
                        carte.donne(travail, b);
                        self.pad_binding = None;
                        echap_pris = true;
                        c.use_press();
                    } else if input.pressed(KeyCode::Escape) {
                        self.pad_binding = None;
                        echap_pris = true;
                    }
                }
                let mut haut = top;
                if !carte.de_base() {
                    if c.button(
                        "Boutons de base",
                        cx,
                        haut,
                        if tel { bw } else { 228.0 },
                        true,
                    ) {
                        carte = manette::Carte::default();
                        self.pad_binding = None;
                    }
                    haut += 24.0 * s;
                }
                top = haut;
                if fps {
                    self.options.pad_map_fps = carte.0;
                } else {
                    self.options.pad_map_build = carte.0;
                }
                for (q, a) in manette::commandes(fps) {
                    liste.push((q.nom(kind, &carte), *a));
                    travaux.push(q.travail());
                }
                liste.push((String::new(), ""));
                liste.push(("Dans les menus :".to_string(), ""));
                travaux.extend([None, None]);
                // (Dans les menus, les boutons ne changent pas de place.)
                for (q, a) in manette::commandes_menus() {
                    liste.push((q.nom(kind, &manette::Carte::default()), *a));
                    travaux.push(None);
                }
                nom_w = 108.0 * s;
                colonnes = if tel { 1 } else { 2 };
                pied = if self.pad_binding.is_some() {
                    "Appuie sur le bouton de la manette qui le fera (Échap : rien ne change)."
                } else if fps {
                    "Stick à moitié : marcher sans bruit. Touche une ligne pour changer son bouton."
                } else {
                    "Deux sauts : voler. Touche une ligne pour changer son bouton."
                };
            } else {
                // (v513) La vitesse de la vue au doigt (le joystick de droite, et le doigt qui
                // vise sur « tirer ») : « pouvoir changer la vitesse dans les commandes, et 2 fois
                // plus rapide de base » (Viendax, 12 décembre, 23 h).
                // (v518) Avec la taille des boutons et le mode gaucher : sur téléphone, une ligne
                // chacun ; sur PC, deux par ligne (la vitesse et la taille, puis gaucher et l'aide
                // à la visée en FPS).
                // (v526) x1 de base (« 2 fois trop forte » une fois le joystick corrigé) ; (v528)
                // x1,1 (« augmente-la à 110 % »).
                let (lo, hi) = (
                    minelib_assets::TOUCH_LOOK_MIN,
                    minelib_assets::TOUCH_LOOK_MAX,
                );
                let v = self.options.touch_look_speed.clamp(lo, hi);
                let label = format!("Vitesse de la vue : x{v:.1}");
                let sw = if tel { bw } else { 220.0 };
                let (gauche, droite) = if tel {
                    (cx, cx)
                } else {
                    (cx - 114.0 * s, cx + 114.0 * s)
                };
                let pas = if tel { 24.0 * s } else { 0.0 };
                if let Some(f) = c.slider(
                    24,
                    &mut self.slider_drag,
                    &label,
                    (v - lo) / (hi - lo),
                    gauche,
                    y,
                    sw,
                ) {
                    self.options.touch_look_speed = ((lo + f * (hi - lo)) * 10.0).round() / 10.0;
                }
                let (lo, hi) = (0.75f32, 1.5f32);
                let t = self.options.touch_button_size.clamp(lo, hi);
                let label = format!("Taille des boutons : x{t:.2}");
                if let Some(f) = c.slider(
                    25,
                    &mut self.slider_drag,
                    &label,
                    (t - lo) / (hi - lo),
                    droite,
                    y + pas,
                    sw,
                ) {
                    // Par pas de 0,05.
                    self.options.touch_button_size = ((lo + f * (hi - lo)) * 20.0).round() / 20.0;
                }
                let ligne = y + pas + if tel { 24.0 * s } else { 25.0 * s };
                let gaucher = format!(
                    "Gaucher : {}",
                    if self.options.touch_left_handed {
                        "oui"
                    } else {
                        "non"
                    }
                );
                if c.button(&gaucher, if fps { gauche } else { cx }, ligne, sw, true) {
                    self.options.touch_left_handed = !self.options.touch_left_handed;
                }
                // (v517) En FPS : l'aide à la visée.
                let mut haut = ligne + 28.0 * s;
                if fps {
                    aide_visee_bouton(&mut c, &mut self.options, droite, ligne + pas, sw);
                    haut += pas;
                }
                top = haut;
                let gaucher = self.options.touch_left_handed;
                liste.extend(
                    tactile::commandes(fps)
                        .iter()
                        .map(|(q, a)| (tactile::du_bon_cote(q, gaucher).to_string(), *a)),
                );
                nom_w = if tel { 120.0 * s } else { 140.0 * s };
                colonnes = 1;
                pied = if minelib_platform::MOBILE {
                    ""
                } else {
                    "Sur PC : avec un écran tactile."
                };
            }
            // Qui (en jaune), ce qu'il fait ; les lignes se serrent dans une fenêtre basse.
            let rows = liste.len().div_ceil(colonnes);
            let row_h = ((done_y - 13.0 * s - top) / rows as f32).clamp(9.0 * s, 12.0 * s);
            let col_w = if colonnes == 2 {
                (314.0 * s).min((c.w - 12.0 * s) / 2.0)
            } else {
                (520.0 * s).min(c.w - 12.0 * s)
            };
            let x_left = cx - col_w * colonnes as f32 / 2.0;
            // (v510) Sur téléphone : une colonne, chaque ligne à sa hauteur (ce que fait un
            // bouton, coupé en lignes s'il est long), puis le pied et « Terminé » dessous.
            if tel {
                let mut ry = top;
                for (i, (qui, quoi)) in liste.iter().enumerate() {
                    if quoi.is_empty() {
                        c.ui.text(x_left, ry, s, WHITE, qui);
                        ry += 12.0 * s;
                        continue;
                    }
                    // (v520) Une ligne de la manette se touche : son bouton change.
                    if let Some(t) = travaux.get(i).copied().flatten() {
                        let n = menu::wrap(quoi, col_w - nom_w - 2.0 * s, s).len().max(1);
                        let h = (n as f32 * 10.0 + 2.0) * s;
                        self.pad_binding = ligne_de_bouton(
                            &mut c,
                            [x_left, ry - s, col_w, h],
                            (fps, t),
                            self.pad_binding,
                        );
                    }
                    let noms = menu::wrap(qui, nom_w - 4.0 * s, s);
                    for (k, l) in noms.iter().enumerate() {
                        c.ui.text(
                            x_left,
                            ry + k as f32 * 10.0 * s,
                            s,
                            chat::YELLOW,
                            l.as_str(),
                        );
                    }
                    let lignes = menu::wrap(quoi, col_w - nom_w - 2.0 * s, s);
                    for (k, l) in lignes.iter().enumerate() {
                        c.ui.text(
                            x_left + nom_w,
                            ry + k as f32 * 10.0 * s,
                            s,
                            WHITE,
                            l.as_str(),
                        );
                    }
                    ry += (lignes.len().max(noms.len()).max(1) as f32 * 10.0 + 2.0) * s;
                }
                ry += 4.0 * s;
                if !pied.is_empty() {
                    let n = c.text_center_wrapped(pied, ry, ds, 10.0 * ds, GREY);
                    ry += n as f32 * 10.0 * ds + 4.0 * s;
                }
                done_y = ry;
            }
            for (i, (qui, quoi)) in liste.iter().enumerate().filter(|_| !tel) {
                let (col, row) = (i / rows, i % rows);
                let x0 = x_left + col as f32 * col_w;
                let ry = top + row as f32 * row_h;
                if quoi.is_empty() {
                    c.ui.text(x0, ry, s, WHITE, qui);
                    continue;
                }
                // (v520) Une ligne de la manette se clique : son bouton change.
                if let Some(t) = travaux.get(i).copied().flatten() {
                    self.pad_binding = ligne_de_bouton(
                        &mut c,
                        [x0 - 2.0 * s, ry - 1.5 * s, col_w - 2.0 * s, row_h],
                        (fps, t),
                        self.pad_binding,
                    );
                }
                c.ui.text(x0, ry, s, chat::YELLOW, &menu::fit(qui, nom_w - 4.0 * s, s));
                c.ui.text(
                    x0 + nom_w,
                    ry,
                    s,
                    WHITE,
                    &menu::fit(quoi, col_w - nom_w - 2.0 * s, s),
                );
            }
            if !pied.is_empty() && !tel {
                text_fit_center(&mut c, pied, done_y - 11.0 * s, GREY);
            }
            let done = c.button("Terminé", cx, done_y, 200.0, true);
            if tel {
                c.contenu(done_y + 24.0 * s);
            }
            if let Some(sess) = &mut self.session {
                sess.keys = self.keys.clone();
            }
            if done || (input.pressed(KeyCode::Escape) && !echap_pris) {
                self.pad_binding = None;
                self.controls_done();
            }
            return;
        }
        // Curseur 0,1 à 8 (plage du jeu Counter-Strike) ; le champ accepte 0,01 à 20.
        let (lo, hi) = (0.1f32, 8.0f32);
        let label = format!(
            "Sensibilité souris ({}) : {}",
            if fps_sens { "FPS" } else { "construction" },
            format_sens(sens)
        );
        let frac = (sens.clamp(lo, hi) - lo) / (hi - lo);
        if let Some(f) = c.slider(
            3,
            &mut self.slider_drag,
            &label,
            frac,
            cx - 34.0 * s,
            y,
            230.0,
        ) {
            sens = ((lo + f * (hi - lo)) * 100.0).round() / 100.0;
            self.sens_text = format_sens(sens);
            self.sens_focus = false;
        }
        let field_clicked = c.text_field(
            "",
            &self.sens_text,
            "1.25",
            cx + 116.0 * s,
            y,
            60.0,
            self.sens_focus,
            time,
        );
        if field_clicked {
            self.sens_focus = true;
            self.binding = None;
        } else if c.click && self.sens_focus {
            self.sens_focus = false; // clic ailleurs : on valide
        }
        c.text_center(
            "Valeurs de Counter-Strike : 0,022° par unité de souris × sensibilité.",
            y + 23.0 * s,
            ds,
            GREY,
        );

        // En attente (depuis une image précédente) : la prochaine touche ou le prochain clic
        // est assigné (Échap annule). Un clic ainsi pris n'active aucun bouton.
        let mut cancel_escape = false;
        if let Some(action) = self.binding {
            if input.pressed(KeyCode::Escape) {
                self.binding = None;
                cancel_escape = true;
            } else if let Some(k) = input
                .pressed_keys()
                .into_iter()
                .find(|k| keys::is_bindable(*k))
            {
                self.keys.bind(action, keys::Bind::Key(k));
                self.binding = None;
            } else if let Some(b) = input.mouse_pressed_any() {
                self.keys.bind(action, keys::Bind::Mouse(b));
                self.binding = None;
                // (v495) Ce clic a servi : son relâcher n'actionne aucun bouton.
                c.use_press();
            }
        }

        // Onglet FPS : marcher et s'accroupir en « maintenir » ou « bascule ».
        let mut top = y + 34.0 * s;
        if self.keys_tab_fps {
            let mode = |t: bool| if t { "bascule" } else { "maintenir" };
            let walk = format!("Marcher : {}", mode(self.keys.walk_toggle));
            let duck = format!("S'accroupir : {}", mode(self.keys.duck_toggle));
            // (v510) Sur téléphone : l'un sous l'autre.
            let (wx, dx, dy, w) = if tel {
                (cx, cx, top + 24.0 * s, bw)
            } else {
                (cx - 124.0 * s, cx + 124.0 * s, top, 240.0)
            };
            if c.button(&walk, wx, top, w, true) {
                self.keys.walk_toggle = !self.keys.walk_toggle;
            }
            if c.button(&duck, dx, dy, w, true) {
                self.keys.duck_toggle = !self.keys.duck_toggle;
            }
            top = dy + 24.0 * s;
        }

        // Une ligne par action : nom, bouton de la touche (cliquer puis appuyer sur la
        // nouvelle touche ou cliquer), bouton X pour la retirer. Deux colonnes ; la molette
        // fait défiler quand tout ne tient pas.
        let actions = keys::Action::tab(self.keys_tab_fps);
        let row_h = if tel { 22.0 * s } else { 20.0 * s };
        let col_w = 244.0 * s;
        // (v510) Sur téléphone : une colonne, en entier (la toile défile).
        let cols = if tel { 1 } else { 2 };
        let rows = actions.len().div_ceil(cols);
        let done_y = if tel {
            top + rows as f32 * row_h + 14.0 * s
        } else {
            c.h * 0.91
        };
        let visible = (((done_y - 14.0 * s - top) / row_h).floor() as usize).max(1);
        let max_scroll = rows.saturating_sub(visible);
        // (v510) Le doigt qui glisse sur la liste (téléphone) : elle le suit.
        if max_scroll > 0 && c.hovered(cx - 256.0 * s, top, 520.0 * s, visible as f32 * row_h) {
            let n = Ctx::liste_ici(row_h, self.keys_scroll > 0, self.keys_scroll < max_scroll);
            self.keys_scroll = (self.keys_scroll as i32 - n).clamp(0, max_scroll as i32) as usize;
        }
        if input.scroll.abs() >= 1.0 {
            self.keys_scroll = if input.scroll > 0.0 {
                self.keys_scroll.saturating_sub(1)
            } else {
                self.keys_scroll + 1
            };
        }
        // Barre de défilement (comme dans l'inventaire créatif) : on attrape le curseur et
        // la liste suit la souris ; un clic dans la barre y saute.
        if max_scroll > 0 {
            let (bx, by, bw, bh) = (
                cx + 256.0 * s,
                top,
                8.0 * s,
                visible as f32 * row_h - 4.0 * s,
            );
            if let Some((mx, my)) = c.cursor {
                if c.click
                    && mx >= bx - 3.0 * s
                    && mx <= bx + bw + 3.0 * s
                    && my >= by
                    && my <= by + bh
                {
                    self.keys_drag = true;
                    c.use_press();
                }
                if self.keys_drag {
                    let frac = ((my - by) / bh).clamp(0.0, 1.0);
                    let first = frac * rows as f32 - visible as f32 / 2.0;
                    self.keys_scroll = first.round().max(0.0) as usize;
                }
            }
            if !c.held {
                self.keys_drag = false;
            }
            self.keys_scroll = self.keys_scroll.min(max_scroll);
            let shown = (visible as f32 / rows as f32).min(1.0);
            let start = self.keys_scroll as f32 / rows as f32;
            c.ui.rect(bx, by, bw, bh, [0.041, 0.041, 0.05, 1.0]);
            c.ui.rect(
                bx + s,
                by + bh * start,
                bw - 2.0 * s,
                (bh * shown).max(4.0 * s),
                [0.578, 0.578, 0.64, 1.0],
            );
        } else {
            self.keys_drag = false;
        }
        self.keys_scroll = self.keys_scroll.min(max_scroll);
        for (i, action) in actions.into_iter().enumerate() {
            let (row, col) = (i / cols, i % cols);
            if row < self.keys_scroll || row >= self.keys_scroll + visible {
                continue;
            }
            let x0 = if tel {
                cx - col_w / 2.0
            } else {
                cx - col_w + col as f32 * (col_w + 6.0 * s)
            };
            let ry = top + (row - self.keys_scroll) as f32 * row_h;
            let grey = action.coming_soon();
            c.ui.text(
                x0,
                ry + 6.0 * s,
                s,
                if grey { GREY } else { WHITE },
                action.label(),
            );
            let waiting = self.binding == Some(action);
            let key = self.keys.get(action);
            let text = if waiting {
                "> ? <".to_string()
            } else {
                key.map_or("aucune".into(), |k| k.name(input))
            };
            if c.button(&text, x0 + 178.0 * s, ry, 92.0, true) {
                self.binding = Some(action);
                self.sens_focus = false;
            }
            if c.button("X", x0 + 236.0 * s, ry, 16.0, key.is_some()) {
                self.keys.unbind(action);
                if self.binding == Some(action) {
                    self.binding = None;
                }
            }
        }
        if max_scroll > 0 || self.keys_tab_fps {
            let mut hint = String::new();
            if max_scroll > 0 {
                hint = format!(
                    "Molette : faire défiler ({}-{} sur {} lignes)",
                    self.keys_scroll + 1,
                    (self.keys_scroll + visible).min(rows),
                    rows
                );
            }
            if self.keys_tab_fps {
                if !hint.is_empty() {
                    hint += "   ";
                }
                hint += "En gris : pas encore dans le jeu (la touche est gardée).";
            }
            c.text_center(&hint, done_y - 11.0 * s, ds, GREY);
        }
        let done = c.button("Terminé", cx, done_y, 200.0, true);
        if tel {
            c.contenu(done_y + 24.0 * s);
        }
        if self.sens_focus {
            for ch in input
                .text
                .chars()
                .filter(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == ',')
            {
                if self.sens_text.len() < 6 {
                    self.sens_text.push(if ch == ',' { '.' } else { ch });
                }
            }
            if input.pressed(KeyCode::Backspace) {
                self.sens_text.pop();
            }
            if input.pressed(KeyCode::Enter) || input.pressed(KeyCode::NumpadEnter) {
                self.sens_focus = false;
            }
        }
        // Valeur tapée : appliquée dès qu'elle est lisible.
        if let Ok(v) = self.sens_text.trim().parse::<f32>() {
            if (minelib_assets::MIN_SENSITIVITY..=minelib_assets::MAX_SENSITIVITY).contains(&v) {
                sens = v;
            }
        }
        if !self.sens_focus {
            self.sens_text = format_sens(sens);
        }
        if fps_sens && self.keys_tab_fps && sens != self.options.sensitivity_fps {
            self.options.sensitivity_fps = sens;
            if let Some(sess) = &mut self.session {
                sess.sensitivity_fps = sens;
            }
        } else if !fps_sens && !self.keys_tab_fps && sens != self.options.sensitivity {
            self.options.sensitivity = sens;
            if let Some(sess) = &mut self.session {
                sess.sensitivity = sens;
            }
        }
        if let Some(sess) = &mut self.session {
            sess.keys = self.keys.clone();
        }
        if done || (input.pressed(KeyCode::Escape) && !cancel_escape) {
            self.controls_done();
        }
    }

    /// Les réglages des commandes se referment : tout est enregistré.
    fn controls_done(&mut self) {
        self.slider_drag = None;
        self.sens_focus = false;
        self.binding = None;
        if let Err(e) = self.options.save(&self.paths.options) {
            log::error!("options : {e:#}");
        }
        if let Err(e) = self.keys.save(&self.paths.root.join("keys.txt")) {
            log::error!("touches : {e}");
        }
        self.screen = Screen::Settings;
    }

    fn graphics_screen(
        &mut self,
        input: &Input,
        size: (u32, u32),
        over_game: bool,
        renderer: &mut Renderer,
    ) {
        if let Some(sess) = &self.session {
            self.config = sess.config();
        }
        let mut cfg = self.config;
        let mut low_latency = renderer.low_latency();
        let mut raytracing = renderer.raytracing();
        let mut scale = renderer.render_scale();
        let mut c = Ctx::new(&mut self.ui, input, size);
        if over_game {
            c.dim(0.7);
        } else {
            c.background();
        }
        let s = c.s;
        // (v510) Sur téléphone : une colonne qui défile avec la toile (tous les réglages, à
        // leur taille), « Lumières » et « Terminé » dessous ; pas de plein écran (un téléphone
        // l'est toujours).
        let tel = menu::telephone();
        let plein = !minelib_platform::MOBILE;
        c.text_center(
            "Paramètres graphiques",
            if tel { 8.0 * s } else { c.h * 0.14 },
            s * 2.0,
            WHITE,
        );
        let cx = c.w / 2.0;
        let step = if tel { 24.0 * s } else { 21.5 * s };
        let ds = c.ds();
        // (v251) « Dans les paramètres graphiques, deux par ligne les boutons et curseurs si c'est
        // trop grand pour l'écran, et la barre de défilement à droite, comme celle de
        // l'inventaire créatif » : les réglages se rangent sur une colonne s'ils tiennent entre
        // le titre et les notes du bas, sinon sur deux ; s'ils ne tiennent toujours pas, ils
        // défilent (molette, barre à droite).
        // (v271) « 2 par colonne les boutons des paramètres graphiques » : toujours deux par
        // ligne. Dans une fenêtre trop étroite pour deux réglages de 300, ils rétrécissent
        // (leur texte aussi) ; une seule colonne seulement sous 150 chacun.
        let several = gpu_report::several_cards();
        let n = 8 + usize::from(plein) + usize::from(several) + usize::from(low_latency.is_some());
        let notes = 1 + usize::from(self.options.point_torches) + usize::from(self.optimus.is_some());
        let top = if tel { 34.0 * s } else { c.h * 0.21 };
        let bottom = c.h * 0.78 - 14.0 * s - notes as f32 * ds * 10.0 - 4.0 * s;
        let avail = (bottom - top).max(step);
        let fit = if tel {
            n
        } else {
            ((avail / step).floor() as usize).max(1)
        };
        let half = ((c.w / s - 24.0) / 2.0 - 10.0).min(300.0).floor();
        let cols = if !tel && half >= 150.0 { 2 } else { 1 };
        let bw = if cols == 2 {
            half
        } else {
            (c.w / s - 16.0).min(300.0)
        };
        let rows = n.div_ceil(cols);
        let vis = fit.min(rows);
        let col_w = if cols == 2 { (bw + 10.0) * s } else { 0.0 };
        let area_w = (bw + 10.0) * s * cols as f32;
        let over = c.hovered(cx - area_w / 2.0, top, area_w, vis as f32 * step);
        Ctx::wheel(input, over, rows, vis, step, &mut self.graphics_scroll);
        if rows > vis {
            let bar_x = cx + area_w / 2.0 + 4.0 * s;
            c.scrollbar(
                bar_x,
                top - 2.0 * s,
                vis as f32 * step,
                rows,
                vis,
                &mut self.graphics_scroll,
                &mut self.graphics_drag,
            );
        } else {
            self.graphics_scroll = 0;
        }
        let scroll = self.graphics_scroll;
        // Place du réglage n° `k` (de gauche à droite, puis de haut en bas), s'il est visible.
        let slot = |k: usize| -> Option<(f32, f32)> {
            let (r, col) = (k / cols, k % cols);
            if r < scroll || r >= scroll + vis {
                return None;
            }
            let x = cx + (col as f32 - (cols as f32 - 1.0) / 2.0) * col_w;
            Some((x, top + (r - scroll) as f32 * step))
        };
        let mut k = 0;
        let mut next = || {
            k += 1;
            slot(k - 1)
        };
        // Distance de rendu : 2 à 64 chunks (curseur plus fin aux petites valeurs).
        let max = session::MAX_VIEW_DISTANCE;
        let ram = self.ram_view_limit;
        let label = if cfg.view_distance > ram {
            format!(
                "Distance de rendu : {} chunks (mémoire : {ram} max)",
                cfg.view_distance
            )
        } else {
            format!("Distance de rendu : {} chunks", cfg.view_distance)
        };
        if let Some((x, y)) = next() {
            let frac = ((cfg.view_distance - 2) as f32 / (max - 2) as f32).sqrt();
            if let Some(f) = c.slider(1, &mut self.slider_drag, &label, frac, x, y, bw) {
                cfg.view_distance = 2 + (f * f * (max - 2) as f32).round() as i32;
            }
        }
        // Échelle de rendu : 50 à 100 % (par pas de 5 %), reconstruite par l'anticrénelage.
        if let Some((x, y)) = next() {
            let label = format!("Échelle de rendu : {} %", (scale * 100.0).round() as i32);
            if let Some(f) = c.slider(
                3,
                &mut self.slider_drag,
                &label,
                (scale - 0.5) / 0.5,
                x,
                y,
                bw,
            ) {
                scale = ((0.5 + f * 0.5) * 20.0).round() / 20.0;
            }
        }
        // Limite de FPS : 30 à 500 par pas de 10, tout à droite = illimité. Moins d'images,
        // moins de chauffe : les FPS restent stables au lieu de baisser quand le PC chauffe.
        if let Some((x, y)) = next() {
            let cur = self.options.fps_max;
            let label = if cur == 0 {
                "Limite de FPS : illimité".to_string()
            } else {
                format!("Limite de FPS : {cur}")
            };
            let frac = if cur == 0 {
                1.0
            } else {
                (cur.clamp(30, 500) - 30) as f32 / 470.0 * 0.985
            };
            if let Some(f) = c.slider(6, &mut self.slider_drag, &label, frac, x, y, bw) {
                self.options.fps_max = if f > 0.985 {
                    0
                } else {
                    (30.0 + f / 0.985 * 470.0).round() as u32 / 10 * 10
                };
            }
        }
        // Raytracing des reflets (écrit pour Minelib : marche sur toutes les cartes).
        if let Some((x, y)) = next() {
            let rt_label = if raytracing {
                "Raytracing (reflets) : activé"
            } else {
                "Raytracing (reflets) : désactivé"
            };
            if c.button(rt_label, x, y, bw, true) {
                raytracing = !raytracing;
            }
        }
        // (v201) Torches en lumières ponctuelles (non par défaut) : autour de soi, chaque
        // torche ou bloc lumineux éclaire comme une lumière ponctuelle de l'éditeur.
        if let Some((x, y)) = next() {
            let pt_label = if self.options.point_torches {
                "Torches ponctuelles : activé"
            } else {
                "Torches ponctuelles : désactivé"
            };
            if c.button(pt_label, x, y, bw, true) {
                self.options.point_torches = !self.options.point_torches;
            }
        }
        // (v443) « Mets une option dans les paramètres graphiques pour activer / désactiver les
        // rayons de la lumière pour tout le jeu ; ça ne doit pas toucher à l'éclairage au sol
        // (ni les ombres et tout autre effet), juste les rayons » (Viendax, 5 décembre).
        if let Some((x, y)) = next() {
            let rays_label = if self.options.light_rays {
                "Rayons de lumière : activé"
            } else {
                "Rayons de lumière : désactivé"
            };
            if c.button(rays_label, x, y, bw, true) {
                self.options.light_rays = !self.options.light_rays;
            }
        }
        if let Some((x, y)) = plein.then(&mut next).flatten() {
            let fs_label = if self.options.fullscreen {
                "Plein écran : oui (F11)"
            } else {
                "Plein écran : non (F11)"
            };
            if c.button(fs_label, x, y, bw, true) {
                self.options.fullscreen = !self.options.fullscreen;
            }
        }
        // (v443) Image sans déchirure (oui par défaut) : chaque image montrée entière, sans
        // plafonner les images par seconde ; coupé : montrée tout de suite (`Immediate`).
        if let Some((x, y)) = next() {
            let tear_label = if self.options.tear_free {
                "Image sans déchirure : activé"
            } else {
                "Image sans déchirure : désactivé"
            };
            if c.button(tear_label, x, y, bw, true) {
                self.options.tear_free = !self.options.tear_free;
            }
        }
        // (v228) Carte graphique : la plus puissante ou la partie intégrée au processeur (moins
        // de chaleur et de batterie), quand la machine en a plusieurs ; compte au prochain
        // lancement.
        if several {
            if let Some((x, y)) = next() {
                let mut gpu_label = if self.options.igpu {
                    "Carte graphique : partie intégrée".to_string()
                } else {
                    "Carte graphique : la plus puissante".to_string()
                };
                let pending = self.options.igpu != self.igpu_at_start;
                if pending {
                    gpu_label.push_str(" (au prochain lancement)");
                }
                // (v495) Coupé en deux : l'option, et ↻ pour redémarrer tout de suite.
                let (flip, restart) = c.button_with_restart(&gpu_label, x, y, bw, true, pending);
                if flip {
                    self.options.igpu = !self.options.igpu;
                }
                if restart {
                    self.request_restart();
                    return;
                }
            }
        }
        // Répartition du processeur (prise en compte au prochain monde chargé).
        if let Some((x, y)) = next() {
            let cpu_label = if self.options.cpu_uniform {
                "Processeur : tous les coeurs"
            } else {
                "Processeur : coeurs réservés"
            };
            if c.button(cpu_label, x, y, bw, true) {
                self.options.cpu_uniform = !self.options.cpu_uniform;
                jobs::set_uniform_sharing(self.options.cpu_uniform);
            }
        }
        // Mode basse latence : seulement si la carte le propose (NVIDIA Reflex, AMD Anti-Lag 2).
        if let Some((kind, on)) = &mut low_latency {
            if let Some((x, y)) = next() {
                let label = format!(
                    "{} : {}",
                    kind.label(),
                    if *on { "activé" } else { "désactivé" }
                );
                if c.button(&label, x, y, bw, true) {
                    *on = !*on;
                }
            }
        }
        let y = top + vis as f32 * step;
        c.text_center(
            "Échelle sous 100 % : monde calculé en plus petit puis reconstruit (plus de FPS).",
            y + 4.0 * s,
            ds,
            GREY,
        );
        let mut hint_y = y + 4.0 * s + ds * 10.0;
        if self.options.point_torches {
            // (v495) En mode FPS, elles ne s'allument pas (les mêmes ombres pour tous).
            let fps = self
                .session
                .as_ref()
                .is_some_and(|s| s.game.mode == save::GameMode::Fps);
            let hint = if fps {
                "Torches ponctuelles : jamais en mode FPS (les mêmes ombres pour tous)."
            } else {
                "Torches ponctuelles : réglages dans « Lumières », onglet Auto."
            };
            c.text_center(hint, hint_y, ds, GREY);
            hint_y += ds * 10.0;
        }
        if let Some(shown) = &self.optimus {
            c.text_center(
                &format!(
                    "Écran sur « {shown} » : active le mode GPU dédié (MUX) pour plus de FPS."
                ),
                hint_y,
                ds,
                GREY,
            );
            hint_y += ds * 10.0;
        }
        // (v215) Les réglages de toutes les lumières (avant : bouton « Réglages » de
        // l'éditeur de lumières), à côté de « Terminé ».
        let by = if tel { hint_y + 6.0 * s } else { c.h * 0.78 };
        let to_lights = c.button("Lumières", cx - 76.0 * s, by, 148.0, true);
        let done = c.button("Terminé", cx + 76.0 * s, by, 148.0, true);
        if tel {
            c.contenu(by + 24.0 * s);
        }
        let leave = done || input.pressed(KeyCode::Escape);
        if to_lights && !leave {
            self.slider_drag = None;
            self.screen = Screen::Lights;
        }

        if cfg.view_distance != self.config.view_distance {
            self.config = cfg;
            if let Some(sess) = &mut self.session {
                sess.apply_config(cfg);
            }
        }
        if raytracing != renderer.raytracing() {
            renderer.set_raytracing(raytracing);
        }
        renderer.set_tear_free(self.options.tear_free);
        if (scale - renderer.render_scale()).abs() > 1e-3 {
            renderer.set_render_scale(scale);
        }
        if let Some((_, on)) = low_latency {
            if renderer.low_latency().is_some_and(|(_, cur)| cur != on) {
                renderer.set_low_latency(on);
            }
        }
        if leave {
            self.slider_drag = None;
            self.options.render_distance = self.config.view_distance;
            if let Some((_, on)) = renderer.low_latency() {
                self.options.low_latency = on;
            }
            self.options.raytracing = renderer.raytracing();
            // (v448) Dans le réglage de la carte qui dessine (la partie intégrée a le sien).
            *gpu_plan::scale_option(&mut self.options, renderer.device_type) =
                renderer.render_scale();
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
            self.screen = Screen::Settings;
        }
    }

    /// (v215) Paramètres graphiques → Lumières : les réglages de toutes les lumières. En jeu,
    /// ceux de la partie, appliqués tout de suite ; hors d'une partie, relus de
    /// `.minelib/lumieres.txt` et enregistrés en sortant.
    fn lights_screen(&mut self, input: &Input, size: (u32, u32), over_game: bool) {
        let sizef = (size.0 as f32, size.1 as f32);
        {
            let mut c = Ctx::new(&mut self.ui, input, size);
            if over_game {
                c.dim(0.7);
            } else {
                c.background();
            }
        }
        let done = match &mut self.session {
            Some(sess) => sess.light_settings_ui(&mut self.ui, sizef, input),
            None => {
                let lights = self.menu_lights.get_or_insert_with(|| {
                    let root = minelib_assets::data_dir();
                    lights::Lights::load(&root, &root)
                });
                self.menu_light_editor
                    .settings_screen(&mut self.ui, input, lights, sizef)
            }
        };
        if done {
            if let Some(mut l) = self.menu_lights.take() {
                l.save_now();
            }
            self.screen = Screen::Graphics;
        }
    }

    /// (v510) Les menus de cette image sur la toile d'un téléphone (`toile.rs`) : leurs entrées
    /// (le curseur suit le défilement ; l'appui d'un doigt qui fait défiler ne clique rien),
    /// leur taille (la toile entière) et leurs bords (décalés du défilement) ; `None` : ils se
    /// dessinent comme avant (un PC, une tablette, ou rien à gagner).
    fn toile_image(
        &mut self,
        ecran: ToileEcran,
        input: &Input,
        size: (u32, u32),
        bords: [f32; 4],
        hauteur_ecran: f32,
    ) -> Option<(Input, (u32, u32), [f32; 4])> {
        if !toile::active() {
            return None;
        }
        let densite = toile::densite();
        let (w, h) = (size.0 as f32, size.1 as f32);
        let (largeur, hauteur) = ecran.mesures()?;
        let p = toile::echelle(densite, w, h, largeur)?;
        // Un autre écran : sa hauteur est à revoir (celle qu'il dira).
        if self.toile_ecran != Some(ecran) {
            self.toile_contenu = None;
        }
        let hauteur = self.toile_contenu.unwrap_or(hauteur);
        let hv = (hauteur * p).max(h).round();
        let plage = hv - h;
        // Un autre écran : on garde où l'on en était dans celui qu'on quitte, et on revient où
        // l'on en était dans celui-ci (en haut s'il est nouveau).
        if self.toile_ecran != Some(ecran) {
            if let Some(avant) = self.toile_ecran {
                self.toile_gardes.retain(|(e, _)| *e != avant);
                self.toile_gardes.push((avant, self.toile.defile));
            }
            self.toile.repart();
            self.toile.defile = self
                .toile_gardes
                .iter()
                .find(|(e, _)| *e == ecran)
                .map(|(_, d)| *d)
                .unwrap_or_else(|| toile::essai_defile() * plage);
            self.toile_ecran = Some(ecran);
        }
        // Essais (`MINELIB_DEFILE`) : défilé d'autant, la hauteur de l'écran connue.
        if toile::essai_defile() > 0.0 {
            self.toile.defile = toile::essai_defile() * plage;
        }
        let sous = menu::liste_sous();
        let image = self
            .toile
            .doigts(&input.fingers, densite, plage, sous, self.time);
        let leve = input.fingers.iter().any(|f| {
            matches!(
                f.phase,
                minelib_platform::FingerPhase::Up | minelib_platform::FingerPhase::Cancel
            )
        });
        menu::glisse_liste(image.liste, leve);
        // La molette (deux doigts, le stick droit d'une manette, une souris) hors d'une liste :
        // la toile défile.
        let molette = sous.is_none() && input.scroll != 0.0;
        if molette {
            self.toile.molette(input.scroll, 24.0 * p);
        }
        let d = self.toile.defile;
        let mut i = input.shifted(0.0, -d);
        if molette {
            i.scroll = 0.0;
        }
        let sur_toile = |(x, y): (f32, f32)| (x - bords[0], y - bords[1] + d);
        let gauche = minelib_platform::Mouse::Left;
        match image.clic {
            toile::Clic::Normal => {}
            toile::Clic::Retenu => i.drop_mouse_buttons(),
            toile::Clic::Appui(a) => {
                i.drop_mouse_buttons();
                i.hold_mouse(gauche, true);
                i.set_mouse_pressed_at(gauche, Some(sur_toile(a)));
            }
            toile::Clic::Tape(a) => {
                i.drop_mouse_buttons();
                i.press_mouse(gauche);
                i.release_mouse(gauche);
                i.set_mouse_pressed_at(gauche, Some(sur_toile(a)));
            }
        }
        let mut b = bords;
        b[1] -= d;
        b[3] = hauteur_ecran - b[1] - hv;
        menu::impose_echelle(Some(p), d);
        menu::impose_vue(h);
        Some((i, (size.0, hv as u32), b))
    }

    /// (v510) Pas de toile à cette image (un PC, une tablette, le jeu sans menu) : la prochaine
    /// repartira de là où l'on en était.
    fn toile_sans(&mut self) {
        self.toile_contenu = None;
        if let Some(avant) = self.toile_ecran.take() {
            self.toile_gardes.retain(|(e, _)| *e != avant);
            self.toile_gardes.push((avant, self.toile.defile));
        }
        menu::impose_echelle(None, 0.0);
        let _ = menu::liste_sous();
    }

    /// (v510) La barre fine, à droite de l'écran, qui dit où l'on est dans la toile (`size` :
    /// l'écran, dans ses bords sûrs ; `hv` : la hauteur de la toile, en pixels).
    fn toile_barre(&mut self, size: (u32, u32), hv: f32) {
        let densite = toile::densite();
        if let Some([x, y, w, h]) = self.toile.barre(size.0 as f32, size.1 as f32, hv, densite) {
            self.ui.rect(x, y, w, h, [1.0, 1.0, 1.0, 0.45]);
        }
    }

    fn draw_message(&mut self, size: (u32, u32), dt: f32) {
        let Some((text, t)) = &mut self.message else {
            return;
        };
        *t -= dt;
        if *t <= 0.0 {
            self.message = None;
            return;
        }
        // (v490) « Un message trop grand en haut de l'écran, mets-le à la ligne, PC et mobile,
        // en faisant attention aux zones non affichées » : il tient dans la largeur (celle que
        // l'encoche et les coins d'un téléphone laissent, voir `on_frame`), sur autant de lignes
        // qu'il faut ; avant, une seule ligne, qui sortait de l'écran des deux côtés.
        // (v510 : sur la toile d'un téléphone, à son échelle.)
        let s = menu::echelle(size.1 as f32);
        // (Traduit d'abord : c'est le texte affiché qui doit tenir.)
        let lines = menu::wrap(&minelib_render::tr(text), size.0 as f32 - 24.0 * s, s);
        let tw = lines.iter().map(|l| Ui::text_width(l, s)).fold(0.0, f32::max);
        let x = (size.0 as f32 - tw) / 2.0;
        let pas = 10.0 * s;
        // (v525) Fond presque opaque : par-dessus le titre d'un menu (sur téléphone, le message
        // en couvre une bonne part), on lisait les deux mélangés (capture de Viendax, 13
        // décembre, « Serveurs de construction » sous le message).
        self.ui.rect(
            x - 6.0 * s,
            4.0 * s,
            tw + 12.0 * s,
            4.0 * s + pas * lines.len() as f32,
            [0.0, 0.0, 0.0, MESSAGE_FOND],
        );
        for (i, l) in lines.iter().enumerate() {
            let lx = (size.0 as f32 - Ui::text_width(l, s)) / 2.0;
            self.ui.text(lx, 7.0 * s + pas * i as f32, s, RED, l.clone());
        }
    }
}

impl GameLoop for Game {
    fn on_ready(&mut self, window: Arc<PlatformWindow>) {
        // (v501) Sans le pack du lancement (déjà pris), celui du jeu (`pack_loaded`).
        if self.startup_pack.is_none() {
            self.pack_loaded = None;
        }
        let pack = self
            .startup_pack
            .take()
            .unwrap_or_else(|| ResourcePack::builtin().expect("pack intégré"));
        // (v490) En jeu, les doigts sont lus par le jeu lui-même (`tactile`).
        minelib_platform::set_game_touch(true);
        // (v228) La carte choisie dans les paramètres graphiques.
        minelib_render::prefer_integrated(self.options.igpu);
        // (v443) Image sans déchirure, ou montrée tout de suite (paramètres graphiques).
        minelib_render::prefer_tear_free(self.options.tear_free);
        self.igpu_at_start = self.options.igpu;
        log::info!("démarrage : fenêtre créée à {:.2} s", boot_s());
        // (v420) DXC, prêt sur le disque depuis le début du jeu (`dxc::start`) : essayé d'abord
        // (FXC sinon) ; le témoin de ses compilations du démarrage est posé (`dxc::compiling`).
        if let Some(dll) = dxc::ready() {
            minelib_render::set_dxc(dll);
            dxc::compiling();
        }
        let renderer = Renderer::new(window, &pack);
        if !renderer.as_ref().is_ok_and(|r| r.shader_compiler == "DXC") {
            dxc::finished();
        }
        match renderer {
            Ok(mut r) => {
                r.set_low_latency(self.options.low_latency);
                r.set_raytracing(self.options.raytracing);
                r.set_render_scale(self.options.render_scale);
                // Répartition du travail selon la carte (et réglages du 1er lancement).
                let first_launch = !self.paths.options.exists();
                gpu_plan::apply(&mut r, &mut self.options, first_launch);
                // Anticrénelage temporel : toujours actif (MINELIB_TAA=0 seulement pour les tests).
                r.set_antialiasing(std::env::var("MINELIB_TAA").map_or(true, |v| v != "0"));
                // Lumières utilisées ces derniers jours : leurs shaders (25 s de compilation
                // sous DirectX) commencent dès que possible, pendant les menus.
                self.warm_lights = lights::used_recently(&self.paths.root) && !r.warm_dyn_lights();
                // Essais : MINELIB_SMOKE_Q=<pas max>,<longueur d'un pas> (qualité des fumigènes).
                if let Ok(q) = std::env::var("MINELIB_SMOKE_Q") {
                    let v: Vec<f32> = q.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                    if v.len() == 2 {
                        r.set_smoke_quality(minelib_render::SmokeQuality {
                            max_steps: v[0] as u32,
                            step: v[1],
                        });
                    }
                }
                self.sysmon.set_gpu_name(&r.adapter_name);
                // Mémoire vidéo : 80 % de la mémoire dédiée de la carte, moins 512 Mo pour
                // l'image, l'anticrénelage et les textures.
                self.vram = minelib_platform::VramMonitor::new(&r.adapter_name)
                    .map(|m| (m, std::time::Instant::now(), false));
                let adapters = minelib_platform::gpu_adapters();
                // (v228) Où est l'écran (écran de debug), combien de cartes (paramètres).
                gpu_report::note(&adapters, &r.adapter_name);
                if let Some(a) = adapters
                    .iter()
                    .find(|a| r.adapter_name.contains(&a.name) || a.name.contains(&r.adapter_name))
                {
                    if a.dedicated > 1 << 30 {
                        r.set_vram_budget((a.dedicated as f64 * 0.8) as u64 - (512 << 20));
                    }
                    // Optimus : l'écran est sur une autre carte, chaque image y est recopiée.
                    // Le basculement (MUX) ne se fait que par le logiciel du portable ou le
                    // BIOS, avec redémarrage : on prévient le joueur.
                    if !a.has_display {
                        if let Some(d) = adapters.iter().find(|d| d.has_display) {
                            self.optimus = Some(d.name.clone());
                            log::info!(
                                "écran sur « {} » : le mode GPU dédié (MUX) donnerait plus de FPS",
                                d.name
                            );
                        }
                    }
                }
                // Cartes graphiques, écran, partie intégrée : bilan dans le journal.
                gpu_report::spawn(r.adapter_name.clone());
                self.current_pack = r.pack_name.clone();
                self.renderer = Some(r);
                self.boot.renderer = Some(boot_s());
            }
            Err(e) => log::error!("initialisation du rendu impossible : {e:#}"),
        }
        // Lancement direct dans un monde (tests, raccourci).
        if self.auto_world.is_some() {
            // Essais : l'image attendue dès la première (pas de ciel seul).
            if let Some(r) = &self.renderer {
                r.wait_world_ready();
            }
        }
        if let Some(name) = self.auto_world.take() {
            let existing = self
                .worlds
                .iter()
                .find(|w| w.meta.name == name)
                .map(|w| w.dir.clone());
            let dir = existing.or_else(|| {
                let seed = std::env::var("MINELIB_SEED")
                    .map(|s| save::parse_seed(&s))
                    .unwrap_or(20_261_108);
                save::create_world(&self.paths.saves, &name, seed).ok()
            });
            if let Some(dir) = dir {
                if std::env::var("MINELIB_EN_LIGNE").is_ok_and(|v| v.trim() == "1") {
                    self.auto_online = Some(dir);
                } else {
                    self.play(dir);
                }
            }
        }
    }

    fn on_resize(&mut self, width: u32, height: u32) {
        if let Some(r) = &mut self.renderer {
            r.resize(width, height);
        }
    }

    fn on_frame(&mut self, window: &PlatformWindow, input: &Input, dt: f32) -> bool {
        // (v251) Essais : MINELIB_PAS_FIXE=<n> (voir plus haut).
        static FIXED: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
        let dt = FIXED
            .get_or_init(|| {
                std::env::var("MINELIB_PAS_FIXE")
                    .ok()
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .filter(|n| n.is_finite() && *n >= 1.0)
            })
            .map_or(dt, |n| 1.0 / n);
        self.time += dt;
        self.frame_no += 1;
        self.frame_dt = dt;
        self.closing_tick();
        self.thermal_tick(dt);
        // (v460) La croix, de nouveau, ou l'écran de fermeture resté trop longtemps : la
        // fenêtre se cache et le son se coupe ; le jeu finit de ranger ses mondes sans elle,
        // puis s'arrête (`closing_tick`). (Pas pour une mise à jour qui attend de redémarrer :
        // son écran reste, jusqu'au redémarrage.)
        if let Some(c) = &mut self.closing {
            // (v487) « Dès qu'on essaie de quitter le jeu, seulement si tu n'as pas le choix
            // d'attendre sa fermeture […] fais la même action que ce bouton-là [réduire], pour
            // que le joueur n'ait pas envie de fermer de force le jeu car la fenêtre reste
            // grande ouverte » (Viendax) : s'il reste des mondes à ranger, la fenêtre se réduit
            // tout de suite dans la barre des tâches, son coupé ; le jeu finit sans elle.
            // (v503) Pas pour un redémarrage (↻) : comme pour une mise à jour, l'écran
            // « Redémarrage du jeu… » reste. Réduite, la fenêtre perdait la main, et le jeu
            // relancé s'ouvrait réduit (« le jeu s'est ouvert minimisé alors qu'il était pas
            // minimisé ni derrière une autre fenêtre », Viendax, 12 décembre, 19 h 47).
            if !c.minimized && !c.hidden && !c.update && !c.relaunch && !c.done && c.left > 0 {
                c.minimized = true;
                window.set_minimized(true);
                crate::audio::set_master(0.0);
                log::info!(
                    "fermeture du jeu : fenêtre réduite tout de suite ; {} monde(s) finissent de \
                     partir au dépôt",
                    c.left
                );
            }
            if !c.hidden
                && (c.hide_asked
                    || (!c.update && !c.relaunch && c.since.elapsed() >= CLOSING_SHOWN))
            {
                c.hidden = true;
                c.update = false;
                window.set_visible(false);
                crate::audio::set_master(0.0);
                log::info!(
                    "fermeture du jeu : fenêtre fermée à {:.1} s ; {} monde(s) finissent de partir \
                     au dépôt sans elle",
                    c.since.elapsed().as_secs_f32(),
                    c.left
                );
            }
            if c.hidden {
                if c.done {
                    self.quit = true;
                }
                std::thread::sleep(Duration::from_millis(50));
                return !self.quit;
            }
        }
        // (v409) Moment où la connexion automatique au compte s'est finie.
        if self.boot.account.is_none() && self.accounts.auto_settled() {
            self.boot.account = Some(boot_s());
        }
        // (v472) Le profil NVIDIA du jeu, écrit tout seul au lancement quand les réglages
        // généraux du pilote le brident ; une seule fois (`profil_nvidia` dans `options.txt`).
        if let Some(o) = self
            .nvidia_profile
            .poll(&self.options.nvidia_profile, self.options.tear_free)
        {
            log::info!("{}", o.log_line());
            self.options.nvidia_profile = o.state().into();
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
            if let Some(m) = o.message() {
                match &mut self.session {
                    Some(s) => s.chat.say(m, chat::YELLOW),
                    None => self.notify(m),
                }
            }
        }
        // (v420) Moment où tous les shaders lancés au démarrage sont prêts (au journal, pour
        // mesurer le lancement) : DXC a fini ses compilations du démarrage (`dxc::finished`).
        if self.boot.shaders.is_none() {
            if let Some(r) = self.renderer.as_ref().filter(|r| r.startup_shaders_ready()) {
                let t = boot_s();
                self.boot.shaders = Some(t);
                log::info!(
                    "shaders du démarrage prêts à {t:.2} s depuis le début du processus (shaders : {} ; {})",
                    r.shader_compiler,
                    r.shader_cache_note()
                );
                dxc::finished();
            }
        }
        // (v355) Fenêtre en arrière-plan : ses bruitages se taisent (réglage, oui par défaut).
        crate::audio::set_background(!input.focused());
        // (v496) Derrière une autre fenêtre, Windows cadence les images du jeu : voulu.
        if let Some(r) = self.renderer.as_mut() {
            r.set_foreground(input.focused());
        }
        self.record_frame_time(dt);
        // (v251) Ctrl+C peu après une capture : copiée. Avant toute autre touche : le C de ce
        // Ctrl+C ne compte pour rien d'autre tant qu'il est tenu (`muted_key`).
        if self.keys.muted_key.is_some_and(|k| !input.held(k)) {
            self.keys.muted_key = None;
        }
        self.copy_last_shot(input);
        if self.auto_online.is_some() && self.accounts.link.is_some() {
            if let Some(dir) = self.auto_online.take() {
                self.host_build(dir);
            }
        }
        // (v318) Essais : rejoindre un serveur de construction (`MINELIB_REJOINDRE`).
        if self.session.is_none() && self.accounts.link.is_some() {
            if let Some(want) = self.auto_join.clone() {
                let found = self
                    .accounts
                    .servers
                    .iter()
                    .find(|e| e.name.contains(want.as_str()))
                    .map(|e| (e.id, e.name.clone()));
                match found {
                    Some((room, name)) => {
                        self.auto_join = None;
                        log::info!("essai : serveur « {want} » rejoint");
                        self.start_joining(&name, "Connexion au monde");
                        self.accounts.room(minelib_net::client::Cmd::Join(room));
                    }
                    None if self.time - self.auto_join_asked > 2.0 => {
                        self.auto_join_asked = self.time;
                        // (Un monde ouvert en ligne pour la première fois est sous liste
                        // blanche : `/whitelist off` dans ce monde pour qu'il paraisse.)
                        log::info!(
                            "essai : « {want} » pas encore dans la liste ({} serveur(s) : {:?})",
                            self.accounts.servers.len(),
                            self.accounts
                                .servers
                                .iter()
                                .map(|e| e.name.as_str())
                                .collect::<Vec<_>>(),
                        );
                        self.accounts.refresh_servers(1);
                    }
                    None => {}
                }
            }
        }
        if let Some(limit) = self.exit_after {
            if self.time > limit {
                log::info!("arrêt automatique après {limit} s");
                return false;
            }
        }
        // Plein écran : F11, ou le bouton des paramètres graphiques.
        if input.pressed(KeyCode::F11) {
            self.options.fullscreen = !self.options.fullscreen;
            if let Err(e) = self.options.save(&self.paths.options) {
                log::error!("options : {e:#}");
            }
        }
        // Le plus proche d'un MUX sans MUX : si un écran est branché sur une prise reliée à la
        // carte qui dessine (souvent la HDMI sur les portables Optimus), le jeu s'y affiche
        // tout seul (vérifié toutes les 3 s : écran branché en cours de partie). L'image n'est
        // alors plus recopiée vers la puce Intel.
        let check = self
            .direct_display
            .0
            .is_none_or(|t| t.elapsed().as_secs_f32() >= 3.0);
        let mut target: Option<winit::monitor::MonitorHandle> = None;
        if check {
            self.direct_display.0 = Some(std::time::Instant::now());
            // (v215) Fréquence de l'écran où est la fenêtre : limite des menus.
            self.refresh_hz = window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz())
                .map(|mhz| mhz as f32 / 1000.0);
            // (v472) Au-delà de cette fréquence (ou de la limite d'images du joueur, si elle est
            // plus basse), la réserve de la carte lisse les rayons de lumière (`lissage.rs` du
            // rendu), puis va aux FPS.
            let limit = self.fps_limit();
            let rate = self
                .refresh_hz
                .filter(|h| *h >= 30.0)
                .map(|h| limit.map_or(h, |l| l.min(h)));
            if let Some(r) = self.renderer.as_mut() {
                r.set_screen_rate(rate);
            }
            if let Some(r) = &self.renderer {
                let outputs = minelib_platform::gpu_output_names(&r.adapter_name);
                target = window
                    .available_monitors()
                    .find(|m| m.name().is_some_and(|n| outputs.contains(&n)));
            }
            let name = target.as_ref().and_then(|m| m.name());
            if name != self.direct_display.1 {
                if let (Some(m), Some(n)) = (&target, &name) {
                    log::info!("écran {n} branché sur la carte qui dessine : le jeu s'y affiche (pas de recopie entre cartes)");
                    self.optimus = None;
                    gpu_report::now_direct();
                    if !self.options.fullscreen {
                        window.set_outer_position(m.position());
                    }
                }
                self.direct_display.1 = name;
                self.applied_fullscreen = None; // replacer le plein écran sur le bon écran
            }
        }
        // (v507) Relancé sans la main (une mise à jour, ↻, pendant que le joueur était
        // ailleurs) : pas de plein écran avant que la fenêtre ait la main
        // (`minelib_platform::focus_pending`) ; winit active la fenêtre en y passant. Elle est
        // rouverte agrandie en attendant.
        if self.applied_fullscreen != Some(self.options.fullscreen)
            && !minelib_platform::focus_pending()
        {
            let monitor = self.direct_display.1.as_ref().and_then(|n| {
                window
                    .available_monitors()
                    .find(|m| m.name().as_ref() == Some(n))
            });
            window.set_fullscreen(
                self.options
                    .fullscreen
                    .then_some(winit::window::Fullscreen::Borderless(monitor)),
            );
            self.applied_fullscreen = Some(self.options.fullscreen);
            log::info!(
                "plein écran : {}",
                if self.options.fullscreen {
                    "oui"
                } else {
                    "non"
                }
            );
        }
        let Some(mut renderer) = self.renderer.take() else {
            return false;
        };
        // (v526) Un téléphone qui chauffe : l'image du monde plus petite (`thermal_tick`).
        renderer.set_heat_scale(self.heat_scale);
        // Voir `on_ready` : la compilation des lumières attendait les shaders du monde.
        if self.warm_lights {
            self.warm_lights = !renderer.warm_dyn_lights();
        }
        let size = renderer.size();
        let sizef = (size.0 as f32, size.1 as f32);
        self.ui.clear();
        // (v490) Les commandes tactiles en jeu (`tactile`) : les doigts de l'image deviennent les
        // touches réglées, la rotation de la vue et les clics que tout le reste de l'image lit
        // (la pause par Échap, F3, le tchat, la partie). Dans une interface (menu, inventaire,
        // tchat), rien : le doigt y est la souris. Sur PC, aucun doigt : rien ne change.
        // (v499) Essais : `MINELIB_ECRAN=commandes[,clavier|manette|tactile][,fps][@<s>]` ouvre
        // les réglages des commandes (sur cette page, cet onglet), <s> secondes après le
        // lancement.
        if let Some(v) = self.auto_screen.clone() {
            let (quoi, quand) = match v.split_once('@') {
                Some((q, t)) => (q, t.trim().parse().unwrap_or(0.0)),
                None => (v.as_str(), 0.0),
            };
            if self.time >= quand {
                self.auto_screen = None;
                let mut mots = quoi.split(',').map(str::trim);
                let premier = mots.next();
                // (v505) `MINELIB_ECRAN=fps` : l'écran du FPS en ligne (la famille qui cherche).
                if premier == Some("fps") {
                    self.screen = Screen::FpsHome;
                }
                // (v517) `MINELIB_ECRAN=inventaire@<s>` : l'inventaire ouvert dans le monde (essais
                // de l'interface en jeu du téléphone).
                if premier == Some("inventaire") {
                    if let Some(s) = &mut self.session {
                        if !s.inventory.open {
                            s.inventory.toggle();
                        }
                    }
                }
                // (v517) `MINELIB_ECRAN=achat@<s>` : le menu d'achat du FPS ouvert (essais).
                if premier == Some("achat") {
                    if let Some(s) = &mut self.session {
                        s.fps.buy_open = true;
                    }
                }
                // (v518) `MINELIB_ECRAN=editeur@<s>` : l'éditeur de lumières ouvert (avec
                // `MINELIB_TACTILE` : tel qu'au doigt, ses flèches et ses boutons) (essais).
                if premier == Some("editeur") {
                    if let Some(s) = &mut self.session {
                        if !s.light_editor.open {
                            s.open_light_editor();
                        }
                        s.light_editor.doigt = std::env::var_os("MINELIB_TACTILE").is_some();
                    }
                }
                // (v513) `MINELIB_ECRAN=demarrage[,<barre>]` : l'écran du démarrage du téléphone,
                // gardé, la barre arrêtée là (0 : l'image des écrans de lancement de l'appli).
                // (v524) `MINELIB_ECRAN=demarrage,suite` : tel qu'au téléphone, jusqu'au menu.
                if premier == Some("demarrage") {
                    let mot = mots.next();
                    let v = mot.and_then(|m| m.parse::<f32>().ok()).unwrap_or(0.0);
                    self.startup = Some(Startup {
                        bar: v,
                        since: 0.0,
                        fixed: (mot != Some("suite")).then_some(v),
                    });
                }
                // (v510) Les autres menus (essais des menus du téléphone).
                let ecran = match premier {
                    Some("titre") => Some(Screen::Title),
                    Some("solo") => Some(Screen::Solo),
                    Some("nouveau") => Some(Screen::NewWorld),
                    Some("packs") => Some(Screen::Packs),
                    Some("parametres") => Some(Screen::Settings),
                    Some("graphiques") => Some(Screen::Graphics),
                    Some("lumieres") => Some(Screen::Lights),
                    Some("son") => Some(Screen::Sound),
                    Some("avances") => Some(Screen::Advanced),
                    Some("multi") => Some(Screen::Multiplayer),
                    Some("hote") => Some(Screen::HostPick),
                    Some("cartes") => Some(Screen::SoloMaps),
                    _ => None,
                };
                if let Some(e) = ecran {
                    self.screen = e;
                }
                if premier == Some("commandes") {
                    self.keys_device = manette::Onglet::premier(
                        self.options.play_style,
                        input.pad.is_some(),
                        minelib_platform::MOBILE,
                    );
                    for m in mots {
                        match m {
                            "clavier" => self.keys_device = manette::Onglet::Clavier,
                            "manette" => self.keys_device = manette::Onglet::Manette,
                            "tactile" => self.keys_device = manette::Onglet::Tactile,
                            "fps" => {
                                self.keys_tab_fps = true;
                                self.options.fps_keys_seen = true;
                            }
                            _ => {}
                        }
                    }
                    self.sens_text = format_sens(if self.keys_tab_fps {
                        self.options.sensitivity_fps
                    } else {
                        self.options.sensitivity
                    });
                    self.screen = Screen::Controls;
                }
            }
        }
        let interface = self.ui_open();
        // (v505) Les familles du FPS en ligne : ce qui a commandé le jeu à cette image, et ce
        // que permet la partie (un appareil plus fort qu'elle ne commande pas avant la manche
        // suivante ; ailleurs, rien ne change).
        let filtre = self.familles_image(input, dt, interface);
        let sans_clavier_souris;
        let input: &Input = if filtre.sans_clavier && !interface {
            let keys = &self.keys;
            sans_clavier_souris = input.without_keyboard_mouse(|k| !familles::controle(keys, k));
            &sans_clavier_souris
        } else {
            input
        };
        // (v499) La façon de jouer choisie et les réglages de la manette, pour la partie.
        // (v505) En partie FPS en ligne, celle que permet la famille de la partie.
        if let Some(s) = &mut self.session {
            s.facon = filtre.facon;
            s.pad_sensitivity = self.options.pad_sensitivity;
            s.touch_look_speed = self.options.touch_look_speed;
            s.aim_assist = self.options.aim_assist;
            s.touch_button_size = self.options.touch_button_size;
            s.touch_left_handed = self.options.touch_left_handed;
            s.pad_map_build = manette::Carte(self.options.pad_map_build);
            s.pad_map_fps = manette::Carte(self.options.pad_map_fps);
            s.pad_invert_y = self.options.pad_invert_y;
        }
        let tactile = self
            .session
            .as_mut()
            .and_then(|s| s.touch_inputs(input, sizef, dt, interface));
        let input: &Input = tactile.as_ref().unwrap_or(input);
        // (v499) La manette, comme les doigts : en jeu, ses sticks et ses boutons deviennent les
        // entrées de l'image (`Session::pad_inputs`) ; dans un menu ou une interface, son stick
        // gauche déplace un curseur, A clique, B revient (`Manette::interface`).
        let a_la_manette = self
            .session
            .as_mut()
            .and_then(|s| s.pad_inputs(input, dt, interface));
        let input: &Input = a_la_manette.as_ref().unwrap_or(input);
        // (Dans les menus, tout marche avec tout, quelle que soit la façon de jouer choisie.)
        self.manette.suit(input, minelib_assets::PlayStyle::Auto);
        // (v520) Un champ de texte a la main et on joue à la manette (PC) : son clavier à
        // l'écran écrit, et la manette ne déplace plus le curseur tant qu'il est ouvert ; ce qui
        // est au-dessus remonte (comme sous le clavier d'un téléphone).
        if let Some(p) = &input.pad {
            self.pad_kind_vu = p.kind;
        }
        let (texte_voulu, champ_clique) = minelib_platform::take_text_wanted();
        let au_clavier =
            self.clavier_manette
                .image(input, texte_voulu, champ_clique, self.manette.vue(), dt);
        let input: &Input = au_clavier.as_ref().unwrap_or(input);
        minelib_platform::set_game_keyboard(
            self.clavier_manette
                .ouvert()
                .then(|| clavier_manette::ClavierManette::hauteur(sizef)),
        );
        let au_curseur = if interface && !self.clavier_manette.ouvert() {
            self.manette.interface(input, sizef, dt)
        } else if interface {
            // (Aucun clic de la manette ne reste commencé pendant qu'il écrit.)
            self.manette.hors_interface();
            None
        } else {
            self.manette.hors_interface();
            None
        };
        let input: &Input = au_curseur.as_ref().unwrap_or(input);
        // (v491) Les actions des doigts sans touche réglée valent aussi pour ce que le jeu lit
        // hors de la partie (la capture d'écran).
        match &self.session {
            Some(s) => self.keys.copy_direct(&s.keys),
            None => self.keys.set_direct(&[], &[]),
        }
        // (v490) « Aucun affichage important […] au niveau d'où se trouvent les encoches caméra
        // […] qu'on ne se retrouve jamais avec un bouton inatteignable ou du texte impossible à
        // lire » (Viendax, 12 décembre) : sur téléphone, tous les menus se dessinent dans les
        // bords sûrs de l'écran (`minelib_platform::safe_insets` : hors de l'encoche, des coins
        // arrondis et du trait d'accueil), d'un seul geste : ils reçoivent pour taille l'écran
        // moins ces bords, leur dessin est décalé d'autant (`Ui::set_safe`), et leur curseur
        // compte depuis là. Seuls les fonds couvrent tout l'écran. Sur PC : rien ne change.
        #[cfg(target_os = "android")]
        mobile::android_frame(size);
        let mut bords = minelib_platform::safe_insets();
        // Le clavier à l'écran couvre le bas : les menus remontent juste assez pour que le
        // champ de texte qui a la main reste visible au-dessus (« je suis bloqué dans le clavier
        // dès que j'en ouvre un », v484 : il se ferme ; ici, on voit ce qu'on tape).
        let monte = minelib_platform::keyboard_shift(
            minelib_platform::take_focused_field(),
            minelib_platform::keyboard_inset(),
            sizef.1,
            (sizef.1 / 30.0).max(12.0),
        );
        let decale;
        let (input_m, size_m): (&Input, (u32, u32)) = if bords == [0.0; 4] && monte == 0.0 {
            (input, size)
        } else {
            let w = (sizef.0 - bords[0] - bords[2]).max(320.0) as u32;
            let h = (sizef.1 - bords[1] - bords[3]).max(200.0) as u32;
            bords[1] -= monte;
            bords[3] += monte;
            decale = input.shifted(bords[0], bords[1]);
            (&decale, (w, h))
        };

        if self.keys.pressed(input, keys::Action::Debug)
            && !self.session.as_ref().is_some_and(|s| s.chat.open)
        {
            self.show_debug = !self.show_debug;
        }
        // F2 : capture d'écran (interface comprise), comme dans Minecraft, même tchat ouvert.
        let mut auto_shot = self.shot_at.is_some_and(|t| self.time >= t);
        if auto_shot {
            self.shot_at = None;
        }
        // (v305) Essais : MINELIB_CAPTURES=<s>,<n> : une capture à chaque image, n images de
        // suite à partir de <s> secondes (ce qui change d'une image à l'autre).
        static SERIES: std::sync::Mutex<Option<(f32, u32)>> = std::sync::Mutex::new(None);
        static SERIES_INIT: std::sync::Once = std::sync::Once::new();
        SERIES_INIT.call_once(|| {
            let v = std::env::var("MINELIB_CAPTURES").unwrap_or_default();
            if let Some((a, b)) = v.split_once(',') {
                if let (Ok(t), Ok(n)) = (a.trim().parse::<f32>(), b.trim().parse::<u32>()) {
                    if let Ok(mut g) = SERIES.lock() {
                        *g = Some((t, n));
                    }
                }
            }
        });
        if let Ok(mut g) = SERIES.lock() {
            if let Some((t, n)) = g.as_mut() {
                if self.time >= *t && *n > 0 {
                    *n -= 1;
                    auto_shot = true;
                }
            }
        }
        // Mode FPS : la touche de CS (F5) ; sinon celle de Minecraft (F2).
        let fps_mode = self
            .session
            .as_ref()
            .is_some_and(|s| s.game.mode == save::GameMode::Fps);
        let shot_key = if fps_mode {
            keys::Action::FpsScreenshot
        } else {
            keys::Action::Screenshot
        };
        if self.keys.pressed(input, shot_key) || auto_shot {
            renderer.request_screenshot();
        }
        if let Some(shot) = renderer.take_screenshot() {
            self.save_screenshot(shot);
        }
        // Clic sur le nom d'une capture dans le tchat : image copiée dans le presse-papier.
        if let Some(path) = self.session.as_mut().and_then(|s| s.chat.clicked.take()) {
            let text = match copy_image_to_clipboard(&path) {
                Ok(()) => (
                    format!(
                        "Capture copiée dans le presse-papier : {}",
                        file_name(&path)
                    ),
                    chat::GREY,
                ),
                Err(e) => {
                    log::warn!("presse-papier : {e:#}");
                    (format!("Copie impossible : {e}"), chat::RED)
                }
            };
            if let Some(s) = &mut self.session {
                s.chat.say(text.0, text.1);
            }
        }

        // Relais : réponses, partie en ligne.
        self.poll_accounts();
        self.doze_upkeep();
        self.handle_game_events();
        self.bt_poll();
        self.skin_upkeep();
        self.maps_upkeep();
        // (v459) Une mise à jour prête à redémarrer le jeu : les mondes du relais de ce PC
        // partent d'abord au dépôt, comme à la fermeture.
        if self.updater.restart_due() && self.closing.is_none() {
            self.request_quit(true);
        }
        let may_restart = self.closing.as_ref().is_none_or(|c| c.update && c.done);
        self.updater.poll(!self.played, may_restart);
        // (v487) « Si je lance le jeu directement sans passer par le lanceur, ça doit […]
        // mettre à jour directement sans clic s'il y a une mise à jour » (Viendax) : sans le
        // lanceur, la mise à jour ne partait d'elle-même qu'avant la première partie. Sur
        // l'accueil, hors de toute partie, elle part aussi sans le bouton (une fois par
        // version : un téléchargement raté ne recommence pas en boucle, le bouton reste).
        let idle = self.session.is_none()
            && self.screen == Screen::Title
            && self.closing.is_none()
            && self.pending_build.is_none();
        if let Some(v) = self.updater.auto_due(idle) {
            log::info!("mise à jour vers la version {v} : lancée sans clic, sur l'accueil");
            self.updater.start();
        }
        // (Le redémarrage n'a pas eu lieu, l'installation impossible : le jeu reste ouvert, son
        // relais repart comme avant.)
        if self.closing.as_ref().is_some_and(|c| c.update && c.done) && !self.updater.restart_due() {
            self.closing = None;
            self.accounts.cancel_put_away();
        }
        // (v495) Le redémarrage demandé par le joueur (bouton ↻) : une fois les mondes rangés.
        // Raté (le lancement refusé) : le jeu reste ouvert, son relais repart comme avant.
        if self.closing.as_ref().is_some_and(|c| c.relaunch && c.done) {
            if let Err(e) = update::relaunch() {
                log::error!("redémarrage du jeu impossible : {e:#}");
                self.closing = None;
                self.accounts.cancel_put_away();
                self.notify(format!("Redémarrage impossible : {e:#}"));
            }
        }
        // (v314) Une version est sortie pendant qu'on joue : dit une fois dans le tchat.
        // Le joueur dont le PC sert de relais ne passe pas par l'accueil, où est le bouton ;
        // or les joueurs déjà à jour ne peuvent plus le rejoindre si le protocole a changé.
        if let Some(v) = self.updater.available.as_ref().map(|r| r.version) {
            if self.update_told != v {
                if let Some(s) = &mut self.session {
                    self.update_told = v;
                    s.chat.say(
                        format!(
                            "Version {v} du jeu disponible : relance le jeu quand tu peux. Si \
                             elle change le réseau, les joueurs à jour ne rejoignent plus \
                             ceux qui ne le sont pas."
                        ),
                        chat::YELLOW,
                    );
                }
            }
        }
        // Partie FPS en ligne commencée : notée (pas de mise à jour, ni par le jeu ni par
        // le lanceur, avant sa fin) ; finie : oubliée. (v495) Finie, ou plus commencée (une
        // partie refaite, revenue à l'échauffement) : « le message doit être mis à jour en fin
        // de partie » (Viendax) ; avant, seulement à la fin vue en direct.
        let net = self.session.as_ref().and_then(|s| s.net.as_ref());
        if let Some(n) = net.filter(|n| !n.is_solo()) {
            if n.in_progress() && self.updater.hold.is_none() {
                update::write_match_lock(&self.paths.root);
                self.updater.hold = Some(update::VERSION);
            } else if !n.in_progress() && self.updater.hold.is_some() {
                update::clear_match_lock(&self.paths.root);
                self.updater.hold = None;
            }
        }
        self.garant_update(dt);

        // Échap : pause / reprise / fermeture de l'inventaire. (v179) Avec « Couper le son
        // des écrans dans le menu » (Paramètres → Son), en solo, la pause met aussi en pause
        // les vidéos des écrans (elles ne repartent pas à la reprise).
        if input.pressed(KeyCode::Escape) {
            match self.screen {
                Screen::Playing => match &mut self.session {
                    Some(s) if s.chat.open => s.chat.close(),
                    Some(s) if s.inventory.open => s.inventory.close(),
                    Some(s) if s.light_editor.open => s.light_editor.escape(),
                    Some(s) if s.fps.buy_open => s.fps.buy_open = false,
                    // On écrit dans la page d'un écran : Échap rend le clavier au jeu.
                    Some(s) if s.keyboard_on_screen() => s.screen_escape(),
                    Some(s) => {
                        if self.options.mute_screens_menu {
                            s.pause_videos();
                        }
                        self.screen = Screen::Paused;
                    }
                    None => self.screen = Screen::Paused,
                },
                Screen::Paused => self.screen = Screen::Playing,
                _ => {}
            }
        }
        // (v179) En ligne, avec la même option : le son des écrans est coupé tant qu'un menu
        // est ouvert par-dessus la partie (pause, paramètres…), et revient ensuite.
        // (v201) Réglage vidéo des torches en lumières ponctuelles.
        if let Some(s) = &mut self.session {
            // (v495) Jamais en mode FPS, même avec l'option : « des gens qui l'ont activée ou
            // non n'ont pas les mêmes ombres, ça peut apporter un avantage inéquitable »
            // (Viendax). En construction, comme avant.
            s.lights.point_torches =
                self.options.point_torches && s.game.mode != save::GameMode::Fps;
            // (v443) Réglage vidéo des rayons de lumière.
            s.lights.rays_on = self.options.light_rays;
        }
        if let Some(s) = &mut self.session {
            let mute =
                self.options.mute_screens_menu && self.screen != Screen::Playing && s.online();
            s.set_screens_volume(if mute {
                0.0
            } else {
                self.options.volume_screens
            });
        }
        // (v234) « Coupe le son de la météo dans Échap » : la pluie et le tonnerre se taisent
        // tant qu'un menu est ouvert par-dessus la partie (Échap, paramètres…).
        crate::audio::weather_hush(self.session.is_some() && self.screen != Screen::Playing);

        // Mémoire vidéo : relevé chaque seconde (bilan des 10 s), et plus de nouvelles pages
        // pour les chunks au-delà de 92 % du budget Windows (reprise sous 85 %).
        if let Some((mon, last, pressure)) = &mut self.vram {
            if last.elapsed().as_secs_f32() >= 1.0 {
                *last = std::time::Instant::now();
                if let Some(t) = minelib_render::thermal::gpu_temp() {
                    minelib_render::perf::gauge("carte graphique (°C)", t);
                }
                if let Some((used, budget)) = mon.query() {
                    let mb = |b: u64| (b / (1024 * 1024)) as f32;
                    minelib_render::perf::gauge("mémoire vidéo utilisée (Mo)", mb(used));
                    minelib_render::perf::gauge("budget mémoire vidéo de Windows (Mo)", mb(budget));
                    let ratio = used as f64 / budget.max(1) as f64;
                    let next = if *pressure {
                        ratio > 0.85
                    } else {
                        ratio > 0.92
                    };
                    if next != *pressure {
                        *pressure = next;
                        renderer.set_vram_pressure(next);
                        if next {
                            log::warn!(
                                "mémoire vidéo presque pleine ({:.0} / {:.0} Mo) : plus de nouveaux chunks en mémoire vidéo",
                                mb(used),
                                mb(budget)
                            );
                        } else {
                            log::info!(
                                "mémoire vidéo de nouveau disponible ({:.0} / {:.0} Mo)",
                                mb(used),
                                mb(budget)
                            );
                        }
                    }
                }
            }
        }

        // Arrivée en jeu (Jouer, Reprendre, rejoindre un serveur…) : le clic qui y mène ne
        // pose ni ne casse de bloc, la souris compte de nouveau une fois relâchée.
        let playing = self.screen == Screen::Playing;
        if playing && !self.was_playing {
            if let Some(s) = &mut self.session {
                s.keys.mouse_muted = true;
            }
        }
        self.was_playing = playing;
        let in_world = self.session.is_some()
            && matches!(
                self.screen,
                Screen::Playing
                    | Screen::Paused
                    | Screen::Packs
                    | Screen::Settings
                    | Screen::Graphics
                    | Screen::Lights
                    | Screen::Controls
                    | Screen::Sound
                    | Screen::Advanced
                    | Screen::DeleteWorld
            );
        // (v513) Une partie ouverte dès le lancement (essais, raccourci) : pas de démarrage.
        if self.session.is_some() && self.startup.as_ref().is_some_and(|s| s.fixed.is_none()) {
            self.startup = None;
        }
        let starting = !in_world && self.closing.is_none() && self.startup.is_some();
        if in_world {
            let active = self.screen == Screen::Playing;
            let frames = debug::frame_summary(&self.frame_times);
            let stats = self.last_stats;
            let sys = self.sysmon.latest();
            let fps_max = self.fps_limit();
            // (v220) Monde pas encore chargé : un écran de chargement le cache, sans
            // l'interface du jeu (voir `Session::loading`).
            let mut loading = None;
            let mut hud_off = false;
            if let Some(s) = &mut self.session {
                // (v273) Tab au tchat : ses amis aussi parmi les pseudos proposés.
                if s.chat.open && input.pressed(KeyCode::Tab) {
                    s.chat.known = self.accounts.friends.iter().map(|f| f.0.clone()).collect();
                }
                // (v353) Ses amis (dans les deux sens) : nos écrans sont à eux aussi, dès qu'ils
                // le deviennent.
                s.set_amis(self.accounts.amis_mutuels());
                s.update(input, dt, &mut renderer, active);
                self.rebase |= s.wants_rebase();
                let _ui = minelib_render::perf::scope("interface");
                loading = s.loading_progress();
                // (v220) Interface masquée (F1, construction) : pas d'écran F3 non plus.
                hud_off = s.hud_off();
                if self.show_debug && loading.is_none() && !hud_off {
                    s.build_debug(frames, sys, &renderer, stats, fps_max);
                }
                if active && loading.is_none() {
                    s.draw_hud(&mut self.ui, sizef, input, self.show_debug);
                    // (v401) La page d'une lyre : les réglages de sa lumière.
                    s.machine_page_ui(&mut self.ui, sizef, input);
                    s.light_editor_ui(&mut self.ui, sizef, input, renderer.dyn_stats());
                }
            }
            // (v445) Le monde qu'on rejoignait est chargé : ses étapes d'avant la partie
            // (`Joining`) ont fini d'être montrées.
            if loading.is_none() {
                if let Some(j) = self.joining.take() {
                    log::info!(
                        "rejoindre « {} » : dans le monde {:.1} s après le clic (partie ouverte \
                         à {:.1} s)",
                        j.name,
                        self.time - j.since,
                        j.opened.unwrap_or(0.0)
                    );
                }
            }
            // (v510) Sur téléphone, les menus (et l'écran d'un monde qui charge) sur la toile qui
            // défile au doigt (`toile.rs`).
            let cle = match self.screen {
                Screen::Playing => loading.as_ref().map(|_| ToileEcran::Chargement),
                e => Some(ToileEcran::Ecran(e)),
            };
            let toile = cle.and_then(|e| self.toile_image(e, input_m, size_m, bords, sizef.1));
            if toile.is_none() {
                self.toile_sans();
            }
            let (input_t, size_t, bords_t) = match &toile {
                Some((i, z, b)) => (i, *z, *b),
                None => (input_m, size_m, bords),
            };
            if let Some(view) = loading {
                // (v490 : dans les bords sûrs de l'écran, comme les menus.)
                self.ui.set_safe(bords_t);
                world_loading_screen(
                    &mut self.ui,
                    input_t,
                    size_t,
                    Some(&view),
                    self.joining.as_ref(),
                    self.time,
                    0.0,
                );
                self.ui.set_safe([0.0; 4]);
            }
            // (v311) `/deleteworld` vient d'être tapé : l'écran de confirmation.
            if self
                .session
                .as_mut()
                .is_some_and(|s| std::mem::take(&mut s.delete_world_asked))
            {
                self.delete_code.clear();
                self.delete_code_needed = false;
                self.screen = Screen::DeleteWorld;
            }
            self.ui.set_safe(bords_t);
            match self.screen {
                Screen::DeleteWorld => self.delete_world_screen(input_t, size_t),
                Screen::Paused => self.pause_menu(input_t, size_t),
                Screen::Packs => self.packs_screen(input_t, size_t, true),
                Screen::Settings => self.settings_screen(input_t, size_t, true),
                Screen::Graphics => self.graphics_screen(input_t, size_t, true, &mut renderer),
                Screen::Lights => self.lights_screen(input_t, size_t, true),
                Screen::Controls => self.controls_screen(input_t, size_t, true),
                Screen::Sound => self.sound_screen(input_t, size_t, true),
                Screen::Advanced => self.advanced_screen(input_t, size_t, true),
                _ => {}
            }
            self.ui.set_safe(bords);
            self.toile_contenu = menu::prends_contenu();
            if toile.is_some() {
                self.toile_barre(size_m, size_t.1 as f32);
            }
            // Monde ouvert dans les toutes premières secondes du jeu : les shaders lourds
            // finissent de se compiler en tâche de fond.
            if !renderer.world_ready() && loading.is_none() {
                let s = (sizef.1 / 300.0).floor().max(1.0);
                let t = "Préparation des shaders…";
                let w = Ui::text_width(t, s);
                self.ui.text((size_m.0 as f32 - w) / 2.0, size_m.1 as f32 * 0.4, s, GOLD, t);
            }
            self.draw_message(size_m, dt);
            self.ui.set_safe([0.0; 4]);
            menu::impose_echelle(None, 0.0);
            // (v499) Le curseur de la manette, dans une interface ouverte par-dessus le jeu.
            // (v520) Son clavier à l'écran, s'il est ouvert, par-dessus tout.
            if interface {
                self.clavier_manette
                    .dessine(&mut self.ui, sizef, self.pad_kind_vu);
                if !self.clavier_manette.ouvert() {
                    self.manette
                        .dessine_curseur(&mut self.ui, menu::echelle_jeu(sizef.1));
                }
            }
            if let Some(s) = &self.session {
                self.last_stats = s.render(
                    &mut renderer,
                    &self.ui,
                    self.show_debug && loading.is_none() && !hud_off,
                    self.time,
                    input.grabbed,
                );
            } else {
                renderer.render_ui(&self.ui);
            }
            // (v445) « Quand on passe la souris sur le lanceur ou le jeu dans la barre des
            // tâches, écrit uniquement… » (Viendax, 5 décembre ; choix : « Minelib » pour le jeu) :
            // le titre de la fenêtre reste « Minelib », sans le monde ni les FPS (ils sont dans le
            // relevé F3 et le journal).
        } else if starting {
            // (v513) Téléphone : le démarrage, jusqu'à ce que le jeu soit prêt.
            self.poll_accounts();
            self.startup_screen(size, minelib_platform::safe_insets(), dt);
            renderer.render_ui(&self.ui);
        } else {
            self.poll_accounts();
            // (v445) Un monde qu'on rejoint, avant que sa partie n'existe : son écran de
            // chargement, à la place du menu d'où on l'a rejoint.
            let joining = self.session.is_none() && self.joining.is_some();
            // (v459) La fermeture du jeu : son écran, à la place de tout autre.
            let closing = self.closing.is_some();
            // (v495) Premier lancement : l'âge d'abord, à la place de tout autre écran.
            let asking = self.ask_age && !closing;
            // (v510) Sur téléphone, sur la toile qui défile au doigt (`toile.rs`).
            let cle = if closing {
                ToileEcran::Fermeture
            } else if asking {
                ToileEcran::Age
            } else if joining {
                ToileEcran::Rejoindre
            } else {
                ToileEcran::Ecran(self.screen)
            };
            let toile = self.toile_image(cle, input_m, size_m, bords, sizef.1);
            if toile.is_none() {
                self.toile_sans();
            }
            let (input_t, size_t, bords_t) = match &toile {
                Some((i, z, b)) => (i, *z, *b),
                None => (input_m, size_m, bords),
            };
            self.ui.set_safe(bords_t);
            if closing {
                self.closing_screen(input_t, size_t);
            } else if asking {
                self.age_ask_screen(input_t, size_t);
            } else if joining {
                self.joining_screen(input_t, size_t);
            }
            match self.screen {
                _ if joining || closing || asking => {}
                Screen::Title => self.title_screen(input_t, size_t),
                Screen::Solo => self.solo_screen(input_t, size_t),
                Screen::NewWorld => self.new_world_screen(input_t, size_t),
                Screen::Packs => self.packs_screen(input_t, size_t, false),
                Screen::Settings => self.settings_screen(input_t, size_t, false),
                Screen::Graphics => self.graphics_screen(input_t, size_t, false, &mut renderer),
                Screen::Lights => self.lights_screen(input_t, size_t, false),
                Screen::Controls => self.controls_screen(input_t, size_t, false),
                Screen::Sound => self.sound_screen(input_t, size_t, false),
                Screen::Advanced => self.advanced_screen(input_t, size_t, false),
                // (Seulement dans un monde : hors d'un monde, retour à l'accueil.)
                Screen::DeleteWorld => self.screen = Screen::Title,
                Screen::Loading => self.loading_screen(input_t, size_t),
                Screen::Multiplayer => self.multiplayer_screen(input_t, size_t),
                Screen::Servers(kind) => self.servers_screen(input_t, size_t, kind),
                Screen::Account(page) => self.account_screen(input_t, size_t, page),
                Screen::HostPick => self.host_pick_screen(input_t, size_t),
                Screen::WorldLimit => self.world_limit_screen(input_t, size_t),
                Screen::FpsHome => self.fps_home_screen(input_t, size_t),
                Screen::SoloMaps => self.solo_maps_screen(input_t, size_t),
                Screen::Playing | Screen::Paused => self.screen = Screen::Title,
            }
            self.ui.set_safe(bords);
            self.toile_contenu = menu::prends_contenu();
            if toile.is_some() {
                self.toile_barre(size_m, size_t.1 as f32);
            }
            self.draw_message(size_m, dt);
            self.ui.set_safe([0.0; 4]);
            menu::impose_echelle(None, 0.0);
            // (v499) Le curseur de la manette, dans les menus. (v520) Son clavier à l'écran.
            self.clavier_manette
                .dessine(&mut self.ui, sizef, self.pad_kind_vu);
            if !self.clavier_manette.ouvert() {
                self.manette
                    .dessine_curseur(&mut self.ui, menu::echelle_jeu(sizef.1));
            }
            renderer.render_ui(&self.ui);
        }
        // Conversion après avoir affiché au moins une image de l'écran d'attente.
        if self.screen == Screen::Loading {
            if let Some((dir, frames)) = self.pending_open.take() {
                if frames >= 2 {
                    self.play(dir);
                    if self.session.is_none() {
                        self.screen = Screen::Solo;
                    }
                } else {
                    self.pending_open = Some((dir, frames + 1));
                }
            } else {
                self.screen = Screen::Solo;
            }
        }
        if std::mem::take(&mut self.rebase) {
            self.rebase_world();
        }
        if std::mem::take(&mut self.clear_meshes) {
            renderer.clear_meshes();
        }
        if let Some(info) = self.pack_request.take() {
            self.select_pack(&mut renderer, &info);
        }
        // (v501) Le pack du jeu en mode FPS, celui du joueur en dehors.
        self.pack_upkeep(&mut renderer);
        self.renderer = Some(renderer);
        self.frames_drawn = self.frames_drawn.saturating_add(1);
        self.limit_fps();
        // (v204) Tout ce qui fait attendre (pilote, file de la carte, image de la fenêtre)
        // se passe ici, juste avant que la fenêtre relise le clavier et la souris : l'image
        // suivante part avec les entrées les plus fraîches.
        if let Some(r) = &mut self.renderer {
            r.next_frame();
            // (v524) iPhone : l'écran de lancement attend qu'une image du jeu soit à l'écran.
            minelib_platform::set_frames_finished(r.frames_finished());
        }
        minelib_render::perf::frame_end();
        !self.quit
    }

    /// (v526) La barre de l'écran de lancement de l'iPhone : les couleurs de celle du démarrage.
    fn splash_colors(&self) -> Vec<[u8; 3]> {
        (0..STARTUP_SEGMENTS)
            .map(|i| menu::logo_color_srgb(i, STARTUP_SEGMENTS))
            .collect()
    }

    /// (v524) iPhone : l'appli passe en arrière-plan : le journal de ce lancement est recopié
    /// là où l'app Fichiers le montre (`mobile::ios_logs_readable`).
    fn on_pause(&mut self) {
        #[cfg(target_os = "ios")]
        mobile::ios_logs_readable();
    }

    /// Le jeu prêt (`startup_ready`) : sur PC, sa fenêtre se montre (`minelib_platform`) ; sur
    /// téléphone, le démarrage laisse la place au menu (`startup_screen`).
    /// (v524) Sans plus regarder si le rendu est là (`self.renderer.is_some()`) : l'écran du
    /// démarrage le demande au milieu de l'image, quand l'image tient le rendu
    /// (`self.renderer.take()`). Il le voyait donc toujours absent, et sa barre s'arrêtait aux
    /// trois quarts sans jamais finir (« ça a bloqué », Viendax, 13 décembre, sur l'iPhone).
    /// Les images comptées (`frames_drawn`) ne le sont qu'avec le rendu.
    fn loaded(&self) -> bool {
        startup_ready(
            self.frames_drawn,
            self.accounts.auto_settled(),
            self.started.elapsed().as_secs_f32(),
        )
    }

    fn on_shown(&mut self) {
        let shown = boot_s();
        // (v445) Casque Bluetooth prioritaire : repris au lancement (`casque`).
        if self.options.bt_first {
            log::info!("casque Bluetooth prioritaire : reprise au lancement");
            self.bt_reclaim();
        }
        // (v426) La connexion au compte a pu finir pendant l'image même où la fenêtre
        // s'affiche (elle n'est notée qu'au début d'une image) : notée ici. Sinon le journal
        // disait « compte à - », et le fichier du lanceur « pas finie », alors que la fenêtre
        // l'avait attendue.
        if self.boot.account.is_none() && self.accounts.auto_settled() {
            self.boot.account = Some(shown);
        }
        let at = |t: Option<f32>| t.map_or("-".to_string(), |t| format!("{t:.2} s"));
        log::info!(
            "fenêtre affichée après {} images, {:.1} s ({}) ; depuis le début du processus : rendu prêt à {}, compte à {}, fenêtre à {shown:.2} s",
            self.frames_drawn,
            self.started.elapsed().as_secs_f32(),
            if self.accounts.logged_in() {
                "compte connecté"
            } else {
                "pas connecté"
            },
            at(self.boot.renderer),
            at(self.boot.account),
        );
        // Le lanceur attend ce fichier pour se fermer. (v409) Écrit à côté puis renommé : le
        // lanceur lit tout de suite les durées qu'il contient.
        if let Some(path) = std::env::var_os("MINELIB_READY_FILE") {
            let path = std::path::PathBuf::from(path);
            let text = ready_text(&self.boot, shown, self.frames_drawn, self.accounts.logged_in());
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, &text).is_err() || std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::write(&path, text);
            }
        }
    }

    fn ui_open(&self) -> bool {
        // (v459) Pendant la fermeture du jeu : souris libre (la croix, de nouveau).
        if self.closing.is_some() {
            return true;
        }
        match self.screen {
            Screen::Playing => self.session.as_ref().is_some_and(|s| {
                s.inventory.open
                    || s.chat.open
                    || s.fps.buy_open
                    || s.cursor_free
                    // (v492) La télé en plein écran : la souris est celle de sa page.
                    || s.tele_en_plein()
                    // Éditeur de lumières : souris libre, sauf pendant qu'elle tourne la vue.
                    || (s.light_editor.open && !s.light_editor.looking)
                    // (v396) « Ne lock plus ma souris quand le jeu est en chargement » : souris
                    // libre derrière l'écran de chargement d'un monde (à l'ouverture, après un
                    // /tp lointain), capturée en y entrant.
                    || s.loading_progress().is_some()
            }),
            _ => true,
        }
    }

    fn on_exit(&mut self) {
        self.save_for_exit();
        // Relais intégré, ou monde repris tenu par la connexion de garant : ses mondes
        // passent tout de suite à leur relais de secours. (v459 : déjà fait, avec ceux qui
        // partent au dépôt, si le jeu a attendu son relais : `request_quit`.)
        if let Some(w) = self.garant_worker.take() {
            w.finish();
        }
        self.accounts.release_relay();
        self.renderer = None; // libère le GPU avant la fermeture de la fenêtre
        update::closing_done(&self.paths.root);
    }

    fn close_requested(&mut self) -> bool {
        // (v460) Une seconde fois pendant qu'il range : la fenêtre se ferme tout de suite, le
        // jeu finit sans elle (avant, v459 : il s'arrêtait là, ses mondes pas toujours posés).
        // Une mise à jour qui attendait ne redémarre plus le jeu : il se ferme (elle reviendra
        // au prochain lancement).
        if let Some(c) = &mut self.closing {
            if !c.hide_asked {
                log::info!("fermeture du jeu : croix, de nouveau : la fenêtre se ferme");
            }
            c.hide_asked = true;
            c.update = false;
            return false;
        }
        self.request_quit(false);
        self.quit
    }
}

impl Game {
    /// Fermeture du jeu en pleine partie : on enregistre quand même. (v459 : sorti de `on_exit`,
    /// pour être fait avant que le relais de ce PC ne range ses mondes, `request_quit`.)
    fn save_for_exit(&mut self) {
        if let Some(mut s) = self.session.take() {
            s.flush_reports();
            // (v462) Nos Évidés au monde qui les garde.
            s.evides_leave();
            if let Err(e) = s.save() {
                log::error!("sauvegarde impossible : {e:#}");
            }
            // (v325) Propriétaire d'un monde en ligne : sa copie le garde (fermé d'abord : elle
            // peut changer de dossier).
            if s.build.as_ref().is_some_and(|b| b.is_owner()) {
                let dir = s.dir.clone();
                drop(s);
                self.keep_online_copy(&dir);
            }
        }
    }
}

/// Cartes déjà jouées en ligne (`maps/partagees.txt`, une signature par ligne).
/// (v220) Écran de chargement d'un monde, par-dessus le jeu (voir `Session::loading`) :
/// fond des menus, ce qu'on attend et une barre (`part`, 0 à 1).
/// L'écran de chargement d'un monde : son titre, sa barre, et (v413) où en est chacune des deux
/// étapes, qui vont en même temps (« Monde : 804/804 chunks · Shaders : 60 % »). Avant, le
/// titre disait « Préparation des shaders… » tant qu'ils n'étaient pas prêts.
/// (v445) Et, pour un monde qu'on rejoint (`joining`), dès le clic : son nom, les étapes
/// d'avant la partie (réveil, connexion, carte…), puis celles du chargement (`view`) sous
/// elles. Avant que la partie n'existe (`view` absent), on ne sait pas combien de temps ça
/// prendra : la barre va et vient (`time`).
/// (v490) Le logo au milieu, le nom dessous, la barre en bas (`loading_frame`), et entre les
/// deux ce qu'on attend. `sous` : la place à garder sous ses lignes (en unités de l'interface :
/// le code de double authentification, `join_code_prompt`). Rend la hauteur (pixels) sous sa
/// dernière ligne.
fn world_loading_screen(
    ui: &mut Ui,
    input: &Input,
    size: (u32, u32),
    view: Option<&session::LoadingView>,
    joining: Option<&Joining>,
    time: f32,
    sous: f32,
) -> f32 {
    let mut c = Ctx::new(ui, input, size);
    let s = c.s;
    // Ses lignes : le titre, le nom du monde, l'étape d'avant la partie, celles du chargement.
    let name = joining.map(|j| j.name.as_str()).filter(|n| !n.is_empty());
    let wait = view.and_then(|v| v.waiting(minelib_render::tr));
    let lines = 1 + usize::from(name.is_some())
        + usize::from(joining.is_some())
        + usize::from(view.is_some())
        + usize::from(wait.is_some());
    let mut line = loading_frame(&mut c, view.map(|v| v.bar), time, lines as f32 * 12.0 + sous);
    c.text_center("Chargement du monde…", line, s, WHITE);
    line += 12.0 * s;
    if let Some(name) = name {
        c.text_center(&format!("« {name} »"), line, s, GREY);
        line += 12.0 * s;
    }
    if let Some(j) = joining {
        c.text_center(&j.line(minelib_render::tr), line, s, GREY);
        line += 12.0 * s;
    }
    match view {
        Some(view) => {
            let steps = view.steps(minelib_render::tr);
            c.text_center(&steps, line, s, GREY);
            line += 12.0 * s;
            if let Some(wait) = wait {
                c.text_center(&wait, line, s, GREY);
                line += 12.0 * s;
            }
        }
        None => {
            let small = (s / 2.0).floor().max(1.0);
            c.text_center("Échap : annuler", c.h - 34.0 * s, small, GREY);
        }
    }
    line
}

/// (v490) « Quand le jeu charge : au mieux une barre de chargement en bas et le logo du jeu au
/// milieu, comme sur le lanceur, minelib écrit en dessous » (Viendax, 12 décembre). Le fond
/// des menus, le logo (`gui/logo`), le nom aux couleurs du logo, et en bas la barre, aux mêmes
/// couleurs (`part` : de 0 à 1 ; sans : on ne sait pas combien de temps ça prendra, un morceau
/// va et vient). `texte` : la hauteur (unités de l'interface) de ce qui sera écrit sous le nom :
/// le logo, le nom et ce texte sont centrés ensemble au-dessus de la barre. Rend la hauteur
/// (pixels) où écrire la première ligne.
/// (v517) Le bouton « Aide à la visée : oui / non » des réglages de la manette et du tactile
/// (onglet FPS), centré en `x`, en haut à `y`, de `largeur` points. Vrai s'il a changé l'option.
/// (v520) Une ligne des réglages de la manette dont on peut changer le bouton : le rectangle
/// `r` éclairé sous le curseur (en jaune quand elle attend son bouton), et cliqué (au relâcher,
/// la règle des boutons) elle attend le bouton qui fera son travail (`ligne` : en FPS ou non,
/// le travail). Rend ce qui attend.
fn ligne_de_bouton(
    c: &mut Ctx,
    r: [f32; 4],
    ligne: (bool, minelib_platform::PadButton),
    attend: Option<(bool, minelib_platform::PadButton)>,
) -> Option<(bool, minelib_platform::PadButton)> {
    let [x, y, w, h] = r;
    if attend == Some(ligne) {
        c.ui.rect(x, y, w, h, [0.95, 0.8, 0.25, 0.35]);
    } else if c.hovered(x, y, w, h) {
        c.ui.rect(x, y, w, h, [1.0, 1.0, 1.0, 0.12]);
    }
    if c.clicked(x, y, w, h) {
        Some(ligne)
    } else {
        attend
    }
}

fn aide_visee_bouton(c: &mut Ctx, options: &mut Options, x: f32, y: f32, largeur: f32) -> bool {
    let label = format!(
        "Aide à la visée : {}",
        if options.aim_assist { "oui" } else { "non" }
    );
    let clic = c.button(&label, x, y, largeur, true);
    if clic {
        options.aim_assist = !options.aim_assist;
    }
    clic
}

fn loading_frame(c: &mut Ctx, part: Option<f32>, time: f32, texte: f32) -> f32 {
    c.background();
    let s = c.s;
    // La barre : en bas, sur six dixièmes de la largeur.
    let (w, h) = ((c.w * 0.6).min(420.0 * s), 4.0 * s);
    let (x, y) = ((c.w - w) / 2.0, c.h - 20.0 * s);
    c.ui.rect(x - s, y - s, w + 2.0 * s, h + 2.0 * s, [0.0, 0.0, 0.0, 0.6]);
    let (from, to) = match part {
        Some(p) => (0.0, p.clamp(0.0, 1.0)),
        None => {
            let (part, k) = waiting_bar(time);
            ((1.0 - part) * k, (1.0 - part) * k + part)
        }
    };
    const N: usize = 40;
    for i in 0..N {
        let (a, b) = (i as f32 / N as f32, (i + 1) as f32 / N as f32);
        let (a, b) = (a.max(from), b.min(to));
        if b > a {
            c.ui.rect(x + w * a, y, w * (b - a), h, menu::logo_color(i, N));
        }
    }
    // Le logo : un multiple entier de ses pixels (net), près du quart de la hauteur ; plus
    // petit s'il le faut pour que tout tienne au-dessus de la barre.
    let logo = minelib_render::textures::LOGO_SIZE as f32;
    let dessous = (6.0 + 16.0 + 10.0 + texte) * s;
    let place = y - 8.0 * s - dessous;
    let k = (c.h / logo / 3.4).floor().min((place / logo).floor()).max(1.0);
    let cote = logo * k;
    let top = ((y - cote - dessous) / 2.0).max(2.0 * s);
    c.ui.image("gui/logo", (c.w - cote) / 2.0, top, cote, cote, WHITE);
    let nom = top + cote + 6.0 * s;
    c.logo_title("MINELIB", c.w / 2.0, nom, s * 2.0);
    nom + 26.0 * s
}

/// (v445) La barre d'un chargement dont on ne connaît pas la durée : un morceau (part de la
/// barre) qui va et vient, en 2,4 s ; où il en est (0 : à gauche, 1 : à droite).
fn waiting_bar(time: f32) -> (f32, f32) {
    let k = (time / 2.4).rem_euclid(1.0);
    (0.3, 1.0 - (1.0 - 2.0 * k).abs())
}

/// (v478) Sous les étapes de l'écran de chargement (`world_loading_screen`) : le code de double
/// authentification que demande le relais du PC où est le monde, tel que le joueur le tape
/// (`wrong` : le dernier était faux).
fn join_code_prompt(
    ui: &mut Ui,
    input: &Input,
    size: (u32, u32),
    y: f32,
    code: &str,
    wrong: bool,
    time: f32,
) {
    let mut c = Ctx::new(ui, input, size);
    let s = c.s;
    let small = (s / 2.0).floor().max(1.0);
    let y = y + 4.0 * s;
    c.text_center(JOIN_CODE_HINT, y, small, GREY);
    if wrong {
        c.text_center(JOIN_CODE_WRONG, y + 10.0 * small, small, RED);
    }
    let cx = c.w / 2.0;
    c.text_field(JOIN_CODE_LABEL, code, "", cx, y + 36.0 * s, 120.0, true, time);
}

/// (v490) La place que prend `join_code_prompt` sous les lignes de l'écran de chargement
/// (unités de l'interface).
const JOIN_CODE_ROOM: f32 = 62.0;

/// (v478) Les textes de `join_code_prompt`.
const JOIN_CODE_HINT: &str =
    "Son relais demande le code de ton appli de double authentification (une seule fois depuis ce PC).";
const JOIN_CODE_WRONG: &str = "Code incorrect : tape le nouveau code de ton appli.";
const JOIN_CODE_LABEL: &str = "Code de double authentification";

fn load_shared(root: &std::path::Path) -> std::collections::HashSet<[u8; 32]> {
    std::fs::read_to_string(root.join("maps").join("partagees.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.len() != 64 {
                return None;
            }
            let mut out = [0u8; 32];
            for (i, b) in out.iter_mut().enumerate() {
                *b = u8::from_str_radix(l.get(2 * i..2 * i + 2)?, 16).ok()?;
            }
            Some(out)
        })
        .collect()
}

/// Ouvre un dossier dans l'explorateur de fichiers du système.
fn open_folder(path: &std::path::Path) {
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    if let Err(e) = std::process::Command::new(cmd).arg(path).spawn() {
        log::warn!("impossible d'ouvrir {} : {e}", path.display());
    }
}

/// Sensibilité affichée : jusqu'à 2 décimales, sans zéros inutiles (1.25, 2, 0.8).
/// (v499) Un onglet : un bouton, souligné de jaune quand c'est lui qui est montré (les noms
/// gardent ainsi tous la même taille). Vrai s'il vient d'être cliqué.
fn tab_button(c: &mut Ctx, label: &str, cx: f32, y: f32, width: f32, on: bool) -> bool {
    let clicked = c.button(label, cx, y, width, true);
    if on {
        let s = c.s;
        let w = width * s;
        c.ui.rect(
            cx - w / 2.0 + 3.0 * s,
            y + 16.0 * s,
            w - 6.0 * s,
            2.0 * s,
            chat::YELLOW,
        );
    }
    clicked
}

/// (v499) Une ligne de texte centrée, à l'échelle de l'interface ; plus petite si elle ne tient
/// pas dans la largeur de la fenêtre (jamais de texte qui dépasse).
fn text_fit_center(c: &mut Ctx, text: &str, y: f32, color: [f32; 4]) {
    let mut ts = c.s;
    while ts > 1.0 && Ui::text_width(text, ts) > c.w - 8.0 * c.s {
        ts -= 1.0;
    }
    let y = y + (c.s - ts) * 4.0;
    c.text_center(text, y, ts, color);
}

/// (v510) Des lignes d'explication sous un réglage, en `y` : sur PC, telles qu'écrites (serrées) ;
/// sur la toile d'un téléphone, mises bout à bout puis coupées à la largeur de l'écran. Rend le
/// bas de la dernière.
fn notes_lignes(c: &mut Ctx, lines: &[&str], y: f32, ds: f32, color: [f32; 4]) -> f32 {
    if menu::telephone() {
        let tout = lines.join(" ");
        let n = c.text_center_wrapped(&tout, y, ds, 10.0 * ds, color);
        return y + n as f32 * 10.0 * ds;
    }
    let mut y = y;
    for line in lines {
        c.text_center(line, y, ds, color);
        y += 7.0 * ds;
    }
    y
}

fn format_sens(v: f32) -> String {
    let t = format!("{v:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn env_parse<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// Journal écrit à la fois dans la console, dans le journal du lancement et dans
/// `minelib.log` (dernier lancement), pour retrouver la cause d'un plantage.
struct Tee(Option<std::fs::File>, Option<std::fs::File>);

impl std::io::Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        // (v307) Les lignes réseau du journal (sans pseudo ni adresse) sont aussi gardées
        // pour le relais, si le joueur a accepté de les partager (`netlog`).
        if minelib_net::netlog::sharing() {
            if let Ok(text) = std::str::from_utf8(buf) {
                for line in text.lines() {
                    // (Après l'en-tête « [date NIVEAU module] ».)
                    let msg = line.split_once("] ").map_or(line, |(_, m)| m);
                    minelib_net::netlog::offer(msg);
                }
            }
        }
        for f in [&mut self.0, &mut self.1].into_iter().flatten() {
            let _ = f.write_all(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        for f in [&mut self.0, &mut self.1].into_iter().flatten() {
            let _ = f.flush();
        }
        Ok(())
    }
}

/// Date et heure UTC lisibles (pour les noms de fichiers du journal).
fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Copie une image (fichier PNG) dans le presse-papier.
fn copy_image_to_clipboard(path: &std::path::Path) -> anyhow::Result<()> {
    let img = image::open(path)?.to_rgba8();
    let (width, height) = img.dimensions();
    copy_rgba_to_clipboard(width, height, img.as_raw())
}

/// (v251) Copie une image (RGBA, 8 bits) dans le presse-papier.
fn copy_rgba_to_clipboard(width: u32, height: u32, rgba: &[u8]) -> anyhow::Result<()> {
    let mut cb = arboard::Clipboard::new()?;
    cb.set_image(arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: std::borrow::Cow::Borrowed(rgba),
    })?;
    Ok(())
}

/// (v251) Dernière capture d'écran, gardée en mémoire pour Ctrl+C.
struct LastShot {
    path: std::path::PathBuf,
    rgba: std::sync::Arc<Vec<u8>>,
    width: u32,
    height: u32,
    /// Moment de la capture (`Game::time`, s).
    at: f32,
}

/// (v251) En jeu (curseur capturé), Ctrl+C copie la dernière capture pendant ce temps après
/// l'avoir prise (s), pas plus : Ctrl et C servent aussi en jeu (courir et zoomer,
/// s'accroupir et la radio). (v262) Dans les menus et le tchat ouvert : toujours.
const SHOT_COPY_S: f32 = 60.0;

/// (v344) Skins demandés au relais. (v348) Au format compact (souvent 1 à 2 Ko, 16 Ko au plus,
/// au lieu de 24 Ko au plus) : 16 par seconde, 16 d'un coup au plus (avant : 4 et 8).
const SKIN_ASKS_PER_S: f32 = 16.0;
const SKIN_ASKS_BURST: f32 = 16.0;
/// (v347) Par un serveur relais d'iroh. (v348) Skins compacts : 4 par seconde (avant : 1).
const SKIN_ASKS_SLOW_PER_S: f32 = 4.0;
/// (v347) Demandes de skins sans réponse, au plus (une seule par un serveur relais d'iroh).
const SKIN_IN_FLIGHT: usize = 2;
/// (v347) Une demande de skin sans réponse libère sa place au bout de ce temps.
const SKIN_REPLY_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// (v347) Après un « plus tard » du relais, plus aucune demande de skin pendant ce temps.
const SKIN_LATER_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// (v347) Combien de skins demander maintenant : les jetons disponibles, et les places
/// libres (`SKIN_IN_FLIGHT` demandes sans réponse au plus, une seule par un serveur relais
/// d'iroh).
fn skin_asks_now(tokens: f32, in_flight: usize, slow: bool) -> usize {
    let flight_max = if slow { 1 } else { SKIN_IN_FLIGHT };
    (tokens.max(0.0).floor() as usize).min(flight_max.saturating_sub(in_flight))
}

#[cfg(test)]
mod skin_pace_tests {
    use super::*;

    /// (v347) « Si y'avait vraiment 4000 joueurs » : les skins ne partent jamais plus vite
    /// que la connexion ne répond. Par un serveur relais d'iroh, une demande à la fois et
    /// (v348) quatre par seconde : des skins compacts, souvent 1 à 2 Ko (16 Ko au plus), loin
    /// des 120 Ko/s que tient ce chemin. (Le relais, lui, n'en envoie pas plus de 30 Ko/s en
    /// tout à ces liens.)
    #[test]
    fn skins_are_asked_no_faster_than_the_link_answers() {
        assert_eq!(skin_asks_now(8.0, 0, false), SKIN_IN_FLIGHT);
        assert_eq!(skin_asks_now(8.0, 1, false), SKIN_IN_FLIGHT - 1);
        assert_eq!(skin_asks_now(8.0, SKIN_IN_FLIGHT, false), 0);
        assert_eq!(skin_asks_now(8.0, 0, true), 1);
        assert_eq!(skin_asks_now(8.0, 1, true), 0);
        assert_eq!(skin_asks_now(0.9, 0, false), 0);
        assert_eq!(skin_asks_now(-3.0, 0, true), 0);
        // Une minute par un serveur relais d'iroh, chaque réponse en 0,2 s, 4 000 joueurs
        // à demander : 240 demandes, et la réserve.
        let (mut tokens, mut asked, mut flight): (f32, usize, Option<f32>) =
            (SKIN_ASKS_BURST, 0, None);
        let dt = 1.0 / 60.0;
        let mut t = 0.0f32;
        while t < 60.0 {
            tokens = (tokens + dt * SKIN_ASKS_SLOW_PER_S).min(SKIN_ASKS_BURST);
            if flight.is_some_and(|at| t - at >= 0.2) {
                flight = None;
            }
            let n = skin_asks_now(tokens, flight.is_some() as usize, true).min(4000 - asked);
            if n > 0 {
                tokens -= n as f32;
                asked += n;
                flight = Some(t);
            }
            t += dt;
        }
        assert!(
            asked <= 240 + SKIN_ASKS_BURST as usize,
            "{asked} demandes en une minute"
        );
        assert!(asked >= 220, "{asked} demandes : elles avancent quand même");
        let src = include_str!("main.rs");
        assert!(src.contains("skin_asks_now(*tokens, self.skin_flight.len(), slow)"));
        assert!(src.contains(".is_some_and(|t| t.elapsed() < SKIN_LATER_WAIT);"));
    }
}

fn stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Jours depuis 1970 → date (algorithme civil de H. Hinnant, domaine public).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Garde les `keep` fichiers les plus récents de `dir` commençant par `prefix`.
fn prune(dir: &std::path::Path, prefix: &str, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
        .map(|e| e.path())
        .collect();
    files.sort();
    let n = files.len().saturating_sub(keep);
    for p in &files[..n] {
        let _ = std::fs::remove_file(p);
    }
}

// (v477) `NvOptimusEnablement` et `AmdPowerXpressRequestHighPerformance` (carte dédiée des
// portables) sont dans `programme.rs` : ils doivent être dans le programme lui-même.

/// Le jeu. Lancé par le programme (`programme.rs`) ou, sur Android, par `mobile::android_main`.
pub fn main() -> anyhow::Result<()> {
    // (v409) Début du processus : les durées du démarrage en partent.
    let _ = boot_s();
    // (v482) iPhone : empreinte de l'appareil et journaux lisibles (voir `mobile::ios_start`).
    #[cfg(target_os = "ios")]
    mobile::ios_start();
    // (v420) Pile de 64 Mo (réservés, pris seulement s'ils servent) pour chaque fil du jeu,
    // comme celle du fil principal (`crates/app/build.rs`) : les fils qui compilent les shaders
    // (DXC, FXC) n'en manquent jamais, même sur les plus gros (« sans risquer un crash »). Avant
    // le premier fil lancé (la valeur est lue une fois).
    if std::env::var_os("RUST_MIN_STACK").is_none() {
        std::env::set_var("RUST_MIN_STACK", (64usize << 20).to_string());
    }
    // (v261) Le navigateur des écrans (Edge), lancé par le jeu : rien d'autre du jeu.
    {
        let mut args = std::env::args();
        if args.nth(1).is_some_and(|a| a == edge::ARG) {
            std::process::exit(edge::main(args.collect()));
        }
    }
    // (v370) Le jeu relancé élevé par la fenêtre administrateur de Windows (contrôle parental) :
    // il écrit le verrou de la machine et s'arrête, sans rien ouvrir d'autre.
    if let Some(code) = parental::aide(&std::env::args().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    // (v472) Le jeu relancé élevé pour écrire son profil NVIDIA (`--profil-nvidia`, rien
    // d'autre) : il l'écrit et s'arrête, sans rien ouvrir d'autre.
    if let Some(code) = nvidia::aide(&std::env::args().collect::<Vec<_>>()) {
        std::process::exit(code);
    }
    // (v398) L'essai réel du plein écran des écrans (voir `screen::essai_plein_ecran`).
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).is_some_and(|a| a == "--essai-plein-ecran") {
            // Big Buck Bunny (Blender), assez longue pour tous les essais.
            let video = args.get(2).filter(|v| crate::watch::valid_id(v)).map_or("aqz-KE-bpKQ", |v| v.as_str());
            std::process::exit(screen::essai_plein_ecran(video));
        }
    }
    // Version annoncée au relais (parties FPS entre jeux de la même version).
    minelib_net::client::GAME_VERSION.store(update::VERSION, std::sync::atomic::Ordering::Relaxed);
    // Essais : MINELIB_FUSION=0, pas de fusion des faces voisines (voir `mesh::merge_flat_faces`).
    if std::env::var("MINELIB_FUSION").is_ok_and(|v| v.trim() == "0") {
        minelib_world::mesh::MERGE_FACES.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    // Processus de bilan des cartes graphiques (lancé par le jeu, voir `gpu_report`).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--bilan-gpu") {
        let logs = minelib_assets::data_dir().join("logs");
        let _ = std::fs::create_dir_all(&logs);
        let file = std::fs::File::create(logs.join("bilan_gpu.txt")).ok();
        env_logger::Builder::new()
            .filter_level(log::LevelFilter::Info)
            .filter_module("wgpu_core", log::LevelFilter::Error)
            .filter_module("wgpu_hal", log::LevelFilter::Error)
            .filter_module("naga", log::LevelFilter::Error)
            .target(env_logger::Target::Pipe(Box::new(Tee(file, None))))
            .init();
        gpu_report::run_process(args.get(2).map_or("", |s| s.as_str()));
        return Ok(());
    }
    // Journaux : `.minelib/logs/minelib_<date>.log` (un par lancement, 20 gardés),
    // plantages dans `.minelib/logs/crash_<date>.txt`, et `.minelib/minelib.log` = dernier.
    let dir = minelib_assets::data_dir();
    let logs = dir.join("logs");
    let _ = std::fs::create_dir_all(&logs);
    let t = stamp();
    let log_path = logs.join(format!("minelib_{t}.log"));
    let crash_path = logs.join(format!("crash_{t}.txt"));
    prune(&logs, "minelib_", 19);
    prune(&logs, "crash_", 19);
    let file = std::fs::File::create(&log_path).ok();
    let latest = std::fs::File::create(dir.join("minelib.log")).ok();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(
        // DHT (mainline) : une ligne par nœud injoignable, des centaines par seconde. Iroh
        // (tunnels) : une ligne par paquet envoyé (« poll_send », « tx »), écrite pendant
        // l'envoi : des centaines par seconde en partie, qui ralentissaient le réseau.
        // (v483) winit 0.30 sur iPhone : « processing non `RedrawRequested` event after the
        // main event loop: AboutToWait » à chaque tour de boucle (son propre ordre des
        // événements, rien d'anormal) : une ligne par image, des milliers par seconde sans
        // image à attendre (1,1 million de lignes en trois minutes le 7 décembre).
        "info,wgpu_core=warn,wgpu_hal=warn,naga=warn,mainline=error,iroh=warn,iroh_relay=warn,\
         iroh_quinn=warn,iroh_quinn_proto=warn,quinn=warn,quinn_proto=warn,tracing=warn,\
         portmapper=warn,netwatch=warn,n0_watcher=warn,hickory_proto=warn,hickory_resolver=warn,\
         swarm_discovery=warn,pkarr=warn,winit::platform_impl::ios::app_state=error",
    ))
    .target(env_logger::Target::Pipe(Box::new(Tee(file, latest))))
    .init();
    log::info!(
        "Minelib v{} ({}) — {} {} — journal : {}",
        update::VERSION,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        log_path.display()
    );
    // (v344) Un seul jeu à la fois sur ce dossier : un second lancement (pendant qu'une
    // mise à jour redémarre le jeu, dont la fenêtre met jusqu'à une minute à s'ouvrir) le dit
    // et s'arrête.
    // (v460) Un jeu qui se ferme encore (ses mondes partent au dépôt, sa fenêtre peut être déjà
    // fermée) : ce lancement l'attend, une minute et un peu plus au plus.
    if !update::hold_instance_lock_waiting(&dir, Duration::from_secs(70)) {
        log::warn!(
            "Minelib est déjà lancé sur ce PC (dossier {}) : ce lancement s'arrête",
            dir.display()
        );
        already_running_note();
        return Ok(());
    }
    // Voie rapide des parties FPS : quand ce jeu sert de passeur, il demande à la box
    // d'ouvrir son port (elle a jusqu'à 10 s pour répondre).
    minelib_net::fast::set_mapper(Box::new(|port| {
        minelib_p2p::portmap::map_udp(port, std::time::Duration::from_secs(10))
    }));
    // Plantage Rust : message, endroit et pile d'appels, dans le journal et un rapport.
    {
        let crash_path = crash_path.clone();
        std::panic::set_hook(Box::new(move |info| {
            let bt = std::backtrace::Backtrace::force_capture();
            let thread = std::thread::current().name().unwrap_or("?").to_string();
            let msg = format!("PLANTAGE (thread {thread}) : {info}\n{bt}");
            log::error!("{msg}");
            let _ = std::fs::write(&crash_path, &msg);
        }));
    }
    // (v420) DXC et le cache des shaders, préparés sur un fil pendant que le jeu se prépare
    // (`dxc`) : prêts quand le rendu est créé.
    dxc::start();
    // Thread du jeu et du rendu : priorité haute, il passe avant les tâches de fond.
    minelib_platform::raise_thread_priority();
    // Plantage hors Rust (pilote…) : rapport ajouté au journal.
    minelib_platform::install_native_crash_handler(log_path.clone());
    let result = Game::new().and_then(|g| minelib_platform::run("Minelib", g));
    match &result {
        Ok(()) => {
            // (v420) Fermé normalement : les compilations de DXC n'ont rien fait planter.
            dxc::finished();
            log::info!("fermeture normale")
        }
        Err(e) => {
            log::error!("erreur fatale : {e:?}");
            let _ = std::fs::write(&crash_path, format!("erreur fatale : {e:?}\n"));
        }
    }
    result
}

/// (v344) Ce qu'on dit à qui lance le jeu une seconde fois.
const ALREADY_RUNNING: &str = "Minelib est déjà ouvert sur ce PC.\n\nS'il vient d'être lancé \
                               (ou de se mettre à jour), sa fenêtre arrive : la préparation des \
                               shaders prend jusqu'à une minute.";

#[cfg(windows)]
fn already_running_note() {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let text = windows::core::HSTRING::from(ALREADY_RUNNING);
    // SAFETY : deux chaînes terminées par zéro qui vivent pendant l'appel.
    unsafe {
        MessageBoxW(
            None,
            &text,
            windows::core::w!("Minelib"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

#[cfg(not(windows))]
fn already_running_note() {
    eprintln!("{ALREADY_RUNNING}");
}

/// Volumes du chat vocal choisis pour chaque joueur (`pseudo=volume`, une ligne chacun).
fn load_volumes(path: &std::path::Path) -> std::collections::HashMap<String, f32> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            Some((k.trim().to_lowercase(), v.trim().parse().ok()?))
        })
        .collect()
}

fn save_volumes(path: &std::path::Path, v: &std::collections::HashMap<String, f32>) {
    let mut lines: Vec<String> = v.iter().map(|(k, x)| format!("{k}={x:.2}")).collect();
    lines.sort();
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

/// (v409) Les durées du démarrage, données au lanceur.
#[cfg(test)]
mod boot_tests {
    use super::*;

    #[test]
    fn the_launcher_gets_the_startup_times() {
        let boot = BootTimes {
            renderer: Some(1.234),
            account: Some(4.5),
            shaders: None,
        };
        let text = ready_text(&boot, 4.61, 3, true);
        assert_eq!(
            text,
            "ok\nrendu prêt à 1,23 s\nconnexion au compte finie à 4,50 s (compte connecté)\nfenêtre montrée à 4,61 s (3 images)\n"
        );
        // Le lanceur d'avant ne regarde que si le fichier existe ; celui de la v409 lit ces
        // lignes, la première reste « ok ».
        assert!(text.starts_with("ok\n"));
        let text = ready_text(&BootTimes::default(), 8.0, 40, false);
        assert!(text.contains("rendu pas prêt") && text.contains("pas finie"), "{text}");
        assert!(boot_s() >= 0.0);
    }
}

/// (v445) « Je dois voir instantanément le chargement du monde et les étapes chargées s'il y
/// en a, peu importe comment je rejoins un monde quand je le peux » (Viendax, 5 décembre).
#[cfg(test)]
mod joining_tests {
    use super::*;

    #[test]
    fn the_loading_screen_shows_the_steps_before_the_world() {
        let plain = |t: &str| t.to_string();
        let mut j = Joining::new("Nouveau monde 18 (Fox)", "Réveil du monde", 10.0);
        assert_eq!(j.line(plain), "Réveil du monde : en cours…");
        j.step("Copie lue chez les gardiens du dépôt", "3/12");
        j.step("Copie lue chez les gardiens du dépôt", "12/12");
        assert_eq!(
            j.line(plain),
            "Réveil du monde : fait · Copie lue chez les gardiens du dépôt : 12/12"
        );
        j.finish(12.5);
        j.finish(14.0);
        assert_eq!(j.opened, Some(2.5), "ouverte au premier `finish`");
        assert!(j.steps.iter().all(|(_, st)| st == STEP_DONE));
        // Chaque étape est un « Libellé : valeur », traduit morceau par morceau.
        for (n, _) in &j.steps {
            assert!(i18n::lookup(1, n).is_some(), "{n}");
        }
        for st in [STEP_RUNNING, STEP_DONE] {
            assert!(i18n::lookup(1, st).is_some(), "{st}");
        }
        // La barre d'une attente sans durée connue reste dans son cadre.
        for i in 0..2000 {
            let (part, k) = waiting_bar(i as f32 * 0.0137);
            assert!((0.0..=1.0).contains(&k) && part > 0.0 && part < 1.0);
        }
    }

    /// (v478) Rejoindre un monde ouvert sur le PC d'un ami : l'écran de chargement dit le monde
    /// cherché sur son relais (le réveil par le dépôt, refusé, n'est pas « fait »), puis le code
    /// de double authentification que son relais demande ; il se tape là, et tout se traduit.
    #[test]
    fn the_loading_screen_tells_how_a_friends_world_is_reached() {
        let mut j = Joining::new("Nouveau monde 18 (Fox)", "Réveil depuis sa copie au dépôt", 1.0);
        let plain = |j: &Joining| j.line(|t| t.to_string());
        j.turn(STEP_OPEN_ELSEWHERE, STEP_SEEK);
        assert_eq!(
            plain(&j),
            "Réveil depuis sa copie au dépôt : ouvert sur un autre PC · Recherche du monde sur son \
             relais : en cours…"
        );
        j.turn(STEP_OPEN_ELSEWHERE, STEP_SEEK);
        assert_eq!(j.steps.len(), 2, "pas deux fois");
        j.step("Connexion à son relais", STEP_RUNNING);
        j.now(STEP_CODE_ASKED);
        assert_eq!(
            plain(&j),
            "Réveil depuis sa copie au dépôt : ouvert sur un autre PC · Recherche du monde sur son \
             relais : fait · Connexion à son relais : code de double authentification demandé"
        );
        j.now(STEP_CODE_SENT);
        j.now(STEP_CODE_WRONG);
        j.now(STEP_RUNNING);
        assert!(plain(&j).ends_with("Connexion à son relais : en cours…"));
        j.finish(9.0);
        assert_eq!(
            plain(&j),
            "Réveil depuis sa copie au dépôt : ouvert sur un autre PC · Recherche du monde sur son \
             relais : fait · Connexion à son relais : fait"
        );
        for t in [
            STEP_SEEK,
            STEP_OPEN_ELSEWHERE,
            STEP_CODE_ASKED,
            STEP_CODE_SENT,
            STEP_CODE_WRONG,
            JOIN_CODE_HINT,
            JOIN_CODE_WRONG,
            JOIN_CODE_LABEL,
        ] {
            for lang in 1..7 {
                assert!(i18n::lookup(lang, t).is_some(), "{t} ({lang})");
            }
        }
        // Le code se tape sur l'écran de chargement, et part à ses 6 chiffres ; les étapes
        // viennent de ce que dit le compte.
        let src = include_str!("main.rs");
        let body = |name: &str| {
            let b = &src[src.find(name).unwrap()..];
            &b[..b.find("\n    }\n").unwrap()]
        };
        let screen = body("fn joining_screen(&mut self");
        assert!(screen.contains("self.accounts.join_code_asked()"));
        assert!(screen.contains("if j.code.len() == 6 {"));
        assert!(screen.contains("self.accounts.send_join_code(code);"));
        assert!(body("fn poll_accounts(&mut self)").contains("self.accounts.take_join_notes()"));
    }

    /// (v481) L'écran de chargement ne reste jamais sans rien qui avance : 60 s sans aucun
    /// changement de ses étapes, il abandonne comme Échap et le dit ; une étape qui avance,
    /// ou une attente qui a son propre délai (le code du joueur, le dépôt, la recherche du
    /// monde), remet le compte à zéro. Une carte illisible le retire aussi.
    #[test]
    fn the_loading_screen_never_waits_forever() {
        let mut j = Joining::new("Nouveau monde 18 (Fox)", "Connexion à son relais", 0.0);
        assert!(!j.watch(1.0, false));
        assert!(!j.watch(60.0, false));
        assert!(j.watch(61.5, false), "61 s sans rien qui change");
        // Une étape qui avance remet le compte à zéro.
        let mut j = Joining::new("Nouveau monde 18 (Fox)", "Connexion au monde", 0.0);
        assert!(!j.watch(0.0, false));
        j.step("Téléchargement de la carte", "10 %");
        assert!(!j.watch(50.0, false));
        j.step("Téléchargement de la carte", "60 %");
        assert!(!j.watch(100.0, false));
        assert!(!j.watch(159.0, false));
        assert!(j.watch(161.0, false));
        // Le temps d'une attente qui a son propre délai ne compte pas.
        let mut j = Joining::new("Nouveau monde 18 (Fox)", "Connexion à son relais", 0.0);
        assert!(!j.watch(0.0, false));
        assert!(!j.watch(300.0, true), "le joueur tape son code");
        assert!(!j.watch(359.0, false));
        assert!(j.watch(361.0, false));
        // Le message de l'abandon se traduit (sauf le nom du monde).
        assert!(i18n::lookup(1, "rien n'a avancé depuis 60 secondes. Réessaie dans un moment.").is_some());
        assert_eq!(JOIN_STALL_S, 60.0, "le texte traduit dit 60 secondes");
        let src = include_str!("main.rs");
        let body = |name: &str| {
            let b = &src[src.find(name).unwrap()..];
            &b[..b.find("\n    }\n").unwrap()]
        };
        let screen = body("fn joining_screen(&mut self");
        assert!(screen.contains("let waits = self.accounts.join_waits_on_its_own();"));
        assert!(screen.contains("j.watch(time, waits)") && screen.contains("self.join_stalled();"));
        assert!(body("fn join_stalled(&mut self)").contains("self.drop_join();"));
        assert!(body("fn cancel_joining(&mut self)").contains("self.drop_join();"));
        let events = body("fn handle_game_events(&mut self)");
        assert!(events.contains("self.join_failed(format!(\"Carte illisible : {e:#}\"));"));
    }

    /// Chaque façon de rejoindre un monde montre l'écran de chargement dès la demande au
    /// relais ; un refus le retire et dit pourquoi.
    #[test]
    fn every_way_to_join_a_world_shows_the_loading_screen_at_once() {
        let src = include_str!("main.rs");
        let body = |name: &str| {
            let b = &src[src.find(name).unwrap()..];
            &b[..b.find("\n    }\n").unwrap()]
        };
        let wake = body("fn wake_world(&mut self");
        assert!(!wake.contains("Réveil de « {} »"), "plus de message en haut de la liste");
        assert_eq!(wake.matches("self.start_joining(").count(), 5);
        assert_eq!(body("fn servers_screen(&mut self").matches("self.start_joining(").count(), 2);
        assert!(body("fn friends_act(&mut self").contains("self.start_joining(&name"));
        let events = body("fn handle_game_events(&mut self)");
        for hook in [
            "self.join_failed(m.clone());",
            "self.join_failed(format!(\"Carte : {m}\"));",
            "Event::Joined { room, .. } if self.join_cancelled && self.searching.is_none() =>",
            "if self.join_cancelled && self.searching.is_none() && self.session.is_none() =>",
        ] {
            assert!(events.contains(hook), "{hook}");
        }
        // L'écran est dessiné à la place du menu d'où on rejoint, et ses étapes restent
        // affichées pendant le chargement du monde.
        let frame = body("fn on_frame(&mut self");
        // (v490 : dans les bords sûrs de l'écran, voir `on_frame` ; v510 : sur la toile d'un
        // téléphone, `input_t` et `size_t`.)
        assert!(frame.contains("self.joining_screen(input_t, size_t);"));
        // (v495) Et à la place de l'écran de l'âge du premier lancement (`asking`).
        assert!(frame.contains("_ if joining || closing || asking => {}"));
        assert!(frame.contains("self.joining.as_ref(),"));
    }

    /// (v459) Le jeu qui se ferme, par la croix, par « Quitter » ou pour redémarrer sur une mise
    /// à jour, laisse d'abord le relais de ce PC ranger ses mondes ; la croix, de nouveau, ferme
    /// tout de suite. (Le relais lui-même : `minelib_relay`, essai
    /// `a_game_closing_right_after_a_world_falls_asleep_puts_it_away_before_leaving`.)
    #[test]
    fn closing_the_game_waits_for_the_relay_to_put_its_worlds_away() {
        let src = include_str!("main.rs");
        let body = |head: &str| {
            let at = src.find(head).unwrap_or_else(|| panic!("{head}"));
            let rest = &src[at..];
            &rest[..rest.find("\n    }\n").unwrap()]
        };
        // (v460) La croix, de nouveau : la fenêtre se cache, le jeu ne s'arrête pas avant
        // d'avoir rangé ses mondes (jamais `true` pendant la fermeture).
        let close = body("fn close_requested(&mut self) -> bool {");
        assert!(close.contains("c.hide_asked = true;") && !close.contains("return true;"));
        assert!(close.contains("self.request_quit(false);"));
        let quit = body("fn request_quit(&mut self, update: bool) {");
        assert!(quit.contains("self.save_for_exit();"));
        assert!(quit.contains("self.accounts.put_away_relay();"));
        assert!(quit.contains("update::note_closing(&self.paths.root);"));
        let tick = body("fn closing_tick(&mut self) {");
        assert!(tick.contains("self.accounts.relay_worlds_out();"));
        assert!(tick.contains("t >= CLOSING_MAX"));
        // (Écrit en deux morceaux : cet essai ne compte pas lui-même.)
        let fin = ["self.quit", " = true;"].concat();
        // (v510) Ce qu'on choisit à l'accueil (sur PC comme sur téléphone) : `title_actions`.
        let title = body("fn title_actions(&mut self");
        assert!(title.contains("self.request_quit(false);") && !title.contains(&fin));
        let frame = body("fn on_frame(&mut self");
        assert!(frame.contains("self.closing_tick();"));
        assert!(frame.contains("window.set_visible(false);"));
        assert!(frame.contains("c.since.elapsed() >= CLOSING_SHOWN"));
        // (v503) Un redémarrage (↻) garde sa fenêtre comme une mise à jour : ni réduite (elle
        // perdrait la main, et le jeu relancé s'ouvrirait réduit) ni cachée.
        assert!(frame.contains("!c.update && !c.relaunch && !c.done && c.left > 0"));
        assert!(frame.contains("(!c.update && !c.relaunch && c.since.elapsed() >= CLOSING_SHOWN)"));
        assert!(src.contains("update::hold_instance_lock_waiting(&dir, Duration::from_secs(70))"));
        assert!(frame.contains("self.updater.poll(!self.played, may_restart);"));
        assert!(frame.contains("self.request_quit(true);"));
        // Une seule fin du jeu : celle de la fermeture, finie fenêtre ouverte ou cachée.
        assert_eq!(src.matches(&fin).count(), 2);
        assert!(tick.contains(&fin) && frame.contains(&fin));
        let platform = include_str!("../../platform/src/lib.rs");
        assert!(platform.contains("if self.game.close_requested() {"));
    }

    /// (v466) Un monde public repris par le relais de secours de ce jeu passe au relais de ce
    /// PC quand ce relais de secours s'arrête sans le confier à un autre : à la fermeture du jeu,
    /// avant que le relais de ce PC ne range ses mondes (sa suite part au dépôt avec eux) ; et
    /// quand le fil de garant s'arrête en jeu (le joueur quitte le monde), à l'image suivante.
    #[test]
    fn a_world_taken_over_here_goes_to_the_relay_of_this_pc() {
        let src = include_str!("main.rs");
        let body = |head: &str| {
            let at = src.find(head).unwrap_or_else(|| panic!("{head}"));
            let rest = &src[at..];
            &rest[..rest.find("\n    }\n").unwrap()]
        };
        let quit = body("fn request_quit(&mut self, update: bool) {");
        let (stop, adopt, away) = (
            quit.find("w.finish();").unwrap(),
            quit.find("self.adopt_repris();").unwrap(),
            quit.find("self.accounts.put_away_relay();").unwrap(),
        );
        assert!(stop < adopt && adopt < away);
        assert!(body("fn garant_update(&mut self, dt: f32) {").contains("self.adopt_repris();"));
        let worker = include_str!("garant_worker.rs");
        let stop = &worker[worker.find("if stop.load(Ordering::Relaxed) {").unwrap()..];
        let (release, export) = (stop.find("s.release() > 0").unwrap(), stop.find("s.export()").unwrap());
        assert!(release < export && stop[export..].contains("REPRIS.lock().unwrap().push(r);"));
    }

    /// (v462) Le monde garde les Évidés : en le quittant, et à la fermeture du jeu, les nôtres
    /// lui sont lâchés avant que le jeu ne le quitte et n'enregistre sa copie.
    #[test]
    fn our_evides_go_to_the_world_before_we_leave_it() {
        let src = include_str!("main.rs");
        let body = |head: &str| {
            let at = src.find(head).unwrap_or_else(|| panic!("{head}"));
            let rest = &src[at..];
            &rest[..rest.find("\n    }\n").unwrap()]
        };
        let leave = body("fn leave_world(&mut self) {");
        let (go, quit) = (leave.find("s.evides_leave();").unwrap(), leave.find("Cmd::Leave").unwrap());
        assert!(go < quit && go < leave.find("s.save()").unwrap());
        let exit = body("fn save_for_exit(&mut self) {");
        assert!(exit.find("s.evides_leave();").unwrap() < exit.find("s.save()").unwrap());
    }
}

/// (v513) Le démarrage du téléphone et les écrans de lancement de l'appli qui le précèdent.
#[cfg(test)]
mod startup_tests {
    use super::*;

    /// La mise en page du démarrage : sur un iPhone 13 couché (3 pixels par point, encoche à
    /// gauche, trait d'accueil en bas) et sur un iPhone SE (2 pixels par point, sans bords).
    #[test]
    fn the_startup_screen_is_laid_out_like_the_launch_screen() {
        let p = startup_layout(2532.0, 1170.0, 3.0, [141.0, 0.0, 141.0, 63.0]);
        assert_eq!(p.k, 3.0, "un point par pixel du logo : 384 pixels");
        assert_eq!(
            p.logo,
            (1074.0, 346.0),
            "le logo et le nom au milieu de l'écran entier"
        );
        assert_eq!((p.name_scale, p.name_y), (9.0, 742.0));
        // 420 points au plus, 8 de haut, son bas à 28 points du bas de la zone sûre.
        assert_eq!(p.track, [636.0, 999.0, 1260.0, 24.0]);
        let p = startup_layout(1334.0, 750.0, 2.0, [0.0; 4]);
        assert_eq!((p.k, p.logo, p.name_y), (2.0, (539.0, 216.0), 480.0));
        assert_eq!(
            p.track,
            [267.0, 678.0, 800.0, 16.0],
            "60 % de la largeur sûre"
        );
        // Le logo et le nom tiennent dans l'image de l'écran de lancement, centrée sur l'écran
        // (rendue par le jeu sur ces deux écrans, son fond compris).
        for (png, w, h, d, bords) in [
            (
                &include_bytes!("../../../ios/demarrage@3x.png")[..],
                2532.0,
                1170.0,
                3.0,
                [141.0, 0.0, 141.0, 63.0],
            ),
            (
                &include_bytes!("../../../ios/demarrage@2x.png")[..],
                1334.0,
                750.0,
                2.0,
                [0.0; 4],
            ),
        ] {
            let img = image::load_from_memory(png).unwrap().to_rgb8();
            let (iw, ih) = (img.width() as f32, img.height() as f32);
            assert!(
                iw % 2.0 == 0.0 && ih % 2.0 == 0.0,
                "pas de demi-pixel une fois centrée"
            );
            let (x0, y0) = ((w - iw) / 2.0, (h - ih) / 2.0);
            let p = startup_layout(w, h, d, bords);
            let side = minelib_render::textures::LOGO_SIZE as f32 * p.k;
            let name_w = 7.0 * 8.0 * p.name_scale + p.name_scale;
            let bottom = p.name_y + 9.0 * p.name_scale;
            assert!(p.logo.0 >= x0 && p.logo.0 + side <= x0 + iw);
            assert!((w - name_w) / 2.0 >= x0 && (w + name_w) / 2.0 <= x0 + iw);
            assert!(p.logo.1 >= y0 && bottom <= y0 + ih);
            assert_eq!(
                img.get_pixel(0, 0).0,
                STARTUP_BACK,
                "le fond du démarrage autour"
            );
        }
    }

    /// L'écran de lancement de l'iPhone (`ios/Lancement.storyboard`) et le fond d'Android
    /// (`android/res`) ont les couleurs et les mesures du démarrage du jeu.
    #[test]
    fn the_launch_screens_use_the_startup_colours_and_sizes() {
        let board = include_str!("../../../ios/Lancement.storyboard");
        let color = |c: [u8; 3]| {
            let f = |v: u8| v as f64 / 255.0;
            format!(
                "red=\"{}\" green=\"{}\" blue=\"{}\" alpha=\"1\"",
                f(c[0]),
                f(c[1]),
                f(c[2])
            )
        };
        assert!(
            board.contains(&color(STARTUP_BACK)),
            "fond : {}",
            color(STARTUP_BACK)
        );
        assert!(
            board.contains(&color(STARTUP_TRACK)),
            "rail : {}",
            color(STARTUP_TRACK)
        );
        for m in [
            "firstAttribute=\"height\" constant=\"8\"",
            "relation=\"lessThanOrEqual\" constant=\"420\"",
            "secondAttribute=\"bottom\" constant=\"28\"",
            "multiplier=\"0.6\" priority=\"750\"",
            "image=\"demarrage\"",
            "contentMode=\"center\"",
            "launchScreen=\"YES\"",
        ] {
            assert!(board.contains(m), "{m}");
        }
        let hex = format!(
            "#FF{:02X}{:02X}{:02X}",
            STARTUP_BACK[0], STARTUP_BACK[1], STARTUP_BACK[2]
        );
        assert!(include_str!("../../../android/res/drawable/demarrage.xml").contains(&hex));
        assert!(include_str!("../../../android/res/values-v31/demarrage.xml").contains(&hex));
        assert!(include_str!("../../../android/jeu/AndroidManifest.xml")
            .contains("android:theme=\"@style/Minelib.Demarrage\""));
        // Les images d'Android sont celles de l'iPhone.
        assert_eq!(
            &include_bytes!("../../../android/res/drawable-xxhdpi/demarrage_logo.png")[..],
            &include_bytes!("../../../ios/demarrage@3x.png")[..]
        );
        assert_eq!(
            &include_bytes!("../../../android/res/drawable-xhdpi/demarrage_logo.png")[..],
            &include_bytes!("../../../ios/demarrage@2x.png")[..]
        );
    }

    /// La barre : un tiers à la première image, elle avance sans arriver au bout tant que le
    /// jeu n'est pas prêt, puis au bout.
    #[test]
    fn the_startup_bar_moves_then_finishes() {
        assert!((startup_goal(false, 0.0) - 0.33).abs() < 1e-6);
        let mut avant = 0.0;
        for t in [0.5, 1.0, 2.0, 4.0, 8.0, 30.0] {
            let g = startup_goal(false, t);
            assert!(g > avant && g < 0.86, "{t} s : {g}");
            avant = g;
        }
        assert_eq!(startup_goal(true, 0.2), 1.0);
        // Sur téléphone seulement : sur PC, la fenêtre reste cachée jusque-là.
        let src = include_str!("main.rs");
        assert!(src.contains("startup: minelib_platform::MOBILE.then_some(Startup {"));
        assert!(src.contains("} else if starting {"));
    }

    /// (v526) « Au début j'étais à 60, puis chute : gère bien, comme sur PC » : un téléphone chaud
    /// garde ses images par seconde (l'image du monde plus petite) ; seulement critique, 30 au
    /// plus. Les couleurs de la barre de l'écran de lancement sont celles de la barre du jeu.
    #[test]
    fn the_phone_keeps_its_frame_rate_when_warm() {
        assert_eq!(heat_policy(0), (None, 1.0));
        assert_eq!(heat_policy(1), (None, 1.0));
        assert_eq!(heat_policy(2), (None, 0.8));
        assert_eq!(heat_policy(3), (Some(30.0), 0.65));
        for i in 0..STARTUP_SEGMENTS {
            let s = menu::logo_color_srgb(i, STARTUP_SEGMENTS);
            let l = menu::logo_color(i, STARTUP_SEGMENTS);
            assert!((srgb_ui(s)[0] - l[0]).abs() < 1e-6 && (srgb_ui(s)[2] - l[2]).abs() < 1e-6);
        }
        assert_eq!(menu::logo_color_srgb(0, STARTUP_SEGMENTS), [70, 225, 255]);
        assert_eq!(
            menu::logo_color_srgb(STARTUP_SEGMENTS - 1, STARTUP_SEGMENTS),
            [235, 70, 255]
        );
    }

    /// (v524) « La barre de chargement charge pas […] ça a bloqué » (Viendax, 13 décembre, sur
    /// l'iPhone) : l'écran du démarrage demandait si le rendu était là au moment où l'image le
    /// tenait, le voyait donc toujours absent, et la barre restait aux trois quarts. Ici, image
    /// par image comme au téléphone : la barre va au bout et le menu vient, le compte connecté
    /// vite (moins de 3 s) ou jamais (8 s au plus).
    #[test]
    fn the_phone_startup_reaches_the_menu() {
        for (settled_at, before) in [(Some(1.5), 2.6), (None, STARTUP_MAX_S + 0.6)] {
            let mut st = Startup {
                bar: 0.0,
                since: 0.0,
                fixed: None,
            };
            let dt = 1.0 / 60.0;
            let (mut t, mut frames, mut last) = (0.0f32, 0u32, 0.0f32);
            let menu = loop {
                let settled = settled_at.is_some_and(|s| t >= s);
                if st.step(startup_ready(frames, settled, t), dt) {
                    break t;
                }
                assert!(st.bar >= last, "la barre ne recule pas ({t:.2} s)");
                last = st.bar;
                frames += 1;
                t += dt;
                assert!(t < 30.0, "jamais au bout : {:.2} à {t:.0} s", st.bar);
            };
            assert!(
                menu <= before,
                "le menu à {menu:.2} s (attendu avant {before} s)"
            );
            assert_eq!(st.bar, 1.0);
        }
        // Moins de trois images dessinées : pas de menu (textures pas encore sur la carte).
        assert!(!startup_ready(2, true, 30.0));
        // Une barre arrêtée par les essais (`MINELIB_ECRAN=demarrage,<barre>`) y reste.
        let mut fixe = Startup {
            bar: 0.4,
            since: 0.0,
            fixed: Some(0.4),
        };
        assert!(!fixe.step(true, 1.0));
        assert_eq!(fixe.bar, 0.4);
        // Ce qui dit « prêt » ne demande plus si le rendu est là (l'image le tient alors).
        let src = include_str!("main.rs");
        let f = &src[src.find("    fn loaded(&self) -> bool {").unwrap()..];
        let f = &f[..f.find("\n    }\n").unwrap()];
        assert!(!f.contains("self.renderer"), "{f}");
    }
}

#[cfg(test)]
mod mouse_tests {
    /// (v396) « Ne lock plus ma souris quand le jeu est en chargement » (Viendax, 29 novembre).
    /// Derrière l'écran de chargement d'un monde, la fenêtre voit une interface ouverte : la
    /// souris est relâchée et un clic ne la capture pas ; elle l'est de nouveau quand cette
    /// « interface » se ferme, en entrant dans le monde (la règle de `minelib_platform`).
    #[test]
    fn the_mouse_is_free_while_a_world_loads() {
        let src = include_str!("main.rs");
        let ui = &src[src.find("fn ui_open(&self) -> bool {").unwrap()..];
        let ui = &ui[..ui.find("\n    }\n").unwrap()];
        assert!(ui.contains("|| s.loading_progress().is_some()"));
        let platform = include_str!("../../platform/src/lib.rs");
        assert!(platform.contains(
            "if open && self.input.grabbed {\n            self.set_grab(false);\n        } \
             else if !open && self.ui_was_open {\n            self.set_grab(true);"
        ));
        assert!(platform.contains("if down && !self.input.grabbed && !self.game.ui_open() {"));
    }
}

/// (v501) Les textures du mode FPS.
#[cfg(test)]
mod pack_tests {
    use super::*;

    /// (v501) « En gm fps, le pack de textures du jeu se charge obligatoirement, quoi qu'il
    /// arrive, et si on change de gm, il revient si on en avait mis un autre » : en mode FPS,
    /// celui du jeu lu dans l'exécutable, quel que soit le choix (même un pack du dossier qui
    /// porte son nom) ; en dehors, le choix du joueur s'il est encore là, sinon celui du jeu.
    #[test]
    fn the_fps_mode_always_has_the_games_textures() {
        let jeu = minelib_assets::DEFAULT_PACK;
        let packs = vec![
            PackInfo {
                name: "Faithful".into(),
                path: std::path::PathBuf::from("Faithful.zip"),
            },
            PackInfo {
                name: jeu.into(),
                path: std::path::PathBuf::from(format!("{jeu}.zip")),
            },
        ];
        assert_eq!(pack_wanted(true, "Faithful", &packs), None);
        assert_eq!(
            pack_wanted(true, jeu, &packs),
            None,
            "même un pack du dossier à son nom"
        );
        assert_eq!(
            pack_wanted(false, "Faithful", &packs).as_deref(),
            Some("Faithful")
        );
        assert_eq!(pack_wanted(false, jeu, &packs).as_deref(), Some(jeu));
        assert_eq!(pack_wanted(false, "Disparu", &packs), None);
        assert_eq!(pack_wanted(false, "", &packs), None);
        // Chaque image : le pack voulu, comparé à d'où vient celui du rendu (pas à son nom) ;
        // le pack choisi pendant le mode FPS gardé pour après.
        let src = include_str!("main.rs");
        let select = &src[src.find("    fn select_pack(&mut self").unwrap()..];
        let select = &select[..select.find("\n    }\n").unwrap()];
        assert!(
            select.find("if self.fps_textures() {").unwrap()
                < select.find("renderer.load_pack(&p);").unwrap()
        );
        assert!(select.contains("self.pack_loaded = Some(info.name.clone());"));
        let upkeep = &src[src.find("    fn pack_upkeep(&mut self").unwrap()..];
        let upkeep = &upkeep[..upkeep.find("\n    }\n").unwrap()];
        assert!(upkeep.contains("if self.pack_loaded == want ||"));
        assert!(upkeep.contains("None => ResourcePack::builtin(),"));
        assert!(!upkeep.contains("pack_name"));
        assert!(src.contains("        self.pack_upkeep(&mut renderer);"));
    }
}
