//! Fichiers du jeu sur le disque : dossier `.minelib`, packs de ressources, options.
//!
//! - Windows : `%APPDATA%\.minelib` (dossier « Roaming » de l'utilisateur)
//! - Linux / macOS : `~/.minelib`
//! - iPhone : `Library/Application Support/.minelib` dans le bac à sable de l'appli
//! - Android : le dossier interne de l'appli, donné au démarrage par `set_data_dir`
//!
//! ```text
//! .minelib/
//!   options.txt
//!   resourcepacks/   packs de textures (dossiers ou .zip)
//!   saves/           un dossier par monde
//! ```

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};

/// Pack fourni avec le jeu, installé au premier lancement.
pub const DEFAULT_PACK: &str = "VoxelArt_Libre";
const DEFAULT_PACK_ZIP: &[u8] = include_bytes!("../../../assets/VoxelArt_Libre.zip");

#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub resourcepacks: PathBuf,
    pub saves: PathBuf,
    pub options: PathBuf,
}

/// (v463) Dossier fixé au démarrage. Android ne donne son dossier interne qu'au lancement
/// (`android_main`) : le code de lancement l'y range, et `data_dir` le lit. Vaut aussi
/// ailleurs (essais, réglage à chaud) ; posé une seule fois.
static OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// (v463) Fixe le dossier des données. À appeler avant toute lecture (sur Android, au tout
/// début de `android_main`, avec le dossier interne de l'appli). Les appels suivants sont
/// ignorés.
pub fn set_data_dir(path: PathBuf) {
    let _ = OVERRIDE.set(path);
}

/// Dossier racine des données du jeu (`MINELIB_HOME`, ou `set_data_dir`, le changent).
pub fn data_dir() -> PathBuf {
    if let Some(p) = OVERRIDE.get() {
        return p.clone();
    }
    if let Some(p) = std::env::var_os("MINELIB_HOME") {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join(".minelib");
        }
    }
    // (v463) iPhone : HOME pointe sur le bac à sable de l'appli ; les données vont dans
    // Library/Application Support (sauvegardé par iCloud, invisible dans l'app Fichiers),
    // là où Apple veut les données d'une appli.
    #[cfg(target_os = "ios")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(".minelib");
        }
    }
    // Android sans `set_data_dir` ne doit pas retomber sur « . » (bac à sable en lecture
    // seule) : au moins un dossier où écrire. En pratique `set_data_dir` est toujours appelé.
    #[cfg(target_os = "android")]
    {
        PathBuf::from("/data/local/tmp/.minelib")
    }
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .unwrap_or_else(|| ".".into());
        PathBuf::from(home).join(".minelib")
    }
}

/// Crée l'arborescence si besoin et installe le pack par défaut.
pub fn init() -> Result<Paths> {
    let root = data_dir();
    let paths = Paths {
        resourcepacks: root.join("resourcepacks"),
        saves: root.join("saves"),
        options: root.join("options.txt"),
        root,
    };
    fs::create_dir_all(&paths.resourcepacks)
        .with_context(|| format!("création de {}", paths.resourcepacks.display()))?;
    fs::create_dir_all(&paths.saves)?;
    let default_zip = paths.resourcepacks.join(format!("{DEFAULT_PACK}.zip"));
    let default_dir = paths.resourcepacks.join(DEFAULT_PACK);
    if !default_zip.exists() && !default_dir.exists() {
        fs::write(&default_zip, DEFAULT_PACK_ZIP)?;
        log::info!("pack par défaut installé : {}", default_zip.display());
    } else if default_zip.exists()
        && fs::read(&default_zip).map_or(true, |old| old != DEFAULT_PACK_ZIP)
    {
        // Nouvelle version du jeu : le pack par défaut installé est remplacé par le sien.
        fs::write(&default_zip, DEFAULT_PACK_ZIP)?;
        log::info!("pack par défaut mis à jour : {}", default_zip.display());
    }
    log::info!("dossier du jeu : {}", paths.root.display());
    Ok(paths)
}

// ---------------------------------------------------------------- options

/// (v448) Échelle de rendu de départ sur la partie graphique intégrée (`Options::render_scale_igpu`) :
/// la moitié. Journal du portable de Viendax sur son Intel UHD (5 décembre, 1 600 × 900, 100 %) :
/// 36 images par seconde sur scène avec 49 lumières (rayons 6,0 ms, lumières 5,5, anticrénelage
/// 4,3, scène 3,4), 110 sans lumière. À 50 %, tout ce qui se calcule à la taille du monde coûte
/// quatre fois moins.
pub const IGPU_SCALE: f32 = 0.5;

/// (v472) Les états du profil NVIDIA du jeu gardés dans `options.txt` (`Options::nvidia_profile`).
pub const NVIDIA_PROFILE_STATES: [&str; 3] = ["ecrit", "refuse", "echec"];

/// (v499) La façon de jouer choisie dans les réglages des commandes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayStyle {
    /// Le jeu suit ce qu'on touche en dernier (clavier et souris, manette, écran).
    #[default]
    Auto,
    Keyboard,
    Pad,
    Touch,
}

impl PlayStyle {
    pub const ALL: [PlayStyle; 4] = [
        PlayStyle::Auto,
        PlayStyle::Keyboard,
        PlayStyle::Pad,
        PlayStyle::Touch,
    ];

    /// Son nom dans `options.txt`.
    pub fn key(self) -> &'static str {
        match self {
            PlayStyle::Auto => "auto",
            PlayStyle::Keyboard => "clavier",
            PlayStyle::Pad => "manette",
            PlayStyle::Touch => "tactile",
        }
    }

    pub fn from_key(k: &str) -> PlayStyle {
        PlayStyle::ALL
            .into_iter()
            .find(|p| p.key() == k.trim())
            .unwrap_or_default()
    }

    /// Son nom dans les réglages.
    pub fn label(self) -> &'static str {
        match self {
            PlayStyle::Auto => "Automatique",
            PlayStyle::Keyboard => "Clavier-souris",
            PlayStyle::Pad => "Manette",
            PlayStyle::Touch => "Tactile",
        }
    }
}

/// (v520) Les boutons de la manette à leur place (voir `Options::pad_map_build`).
pub const PAD_MAP_BASE: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

/// (v520) Une place des boutons lue dans les options (« 0,1,2,… ») : chaque bouton une fois,
/// sinon rien (on garde celle de base).
fn pad_map_lue(v: &str) -> Option<[u8; 16]> {
    let n: Vec<u8> = v
        .split(',')
        .map(|x| x.trim().parse().ok())
        .collect::<Option<_>>()?;
    let m: [u8; 16] = n.try_into().ok()?;
    let mut vus = [false; 16];
    for &b in &m {
        if b >= 16 || std::mem::replace(&mut vus[b as usize], true) {
            return None;
        }
    }
    Some(m)
}

fn pad_map_ecrite(m: &[u8; 16]) -> String {
    m.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
}

/// Options persistées (`clé=valeur` par ligne).
#[derive(Clone, Debug)]
pub struct Options {
    pub resource_pack: String,
    /// Distance de rendu, en chunks.
    pub render_distance: i32,
    /// NVIDIA Reflex / AMD Anti-Lag 2 (si la carte le propose) : le pilote fait attendre
    /// le jeu à chaque image. Enregistré sous « reflex » depuis la v129 : l'ancien réglage
    /// (« low_latency ») voulait dire « essayé par le jeu quand il le juge utile », ce qui
    /// coûtait des images même après ; chacun repart de « désactivé ».
    pub low_latency: bool,
    /// Sensibilité de la souris, valeur Counter-Strike (0,022° par unité de souris × valeur).
    pub sensitivity: f32,
    /// Sensibilité en mode FPS (réglée à part de la construction).
    pub sensitivity_fps: f32,
    /// Reflets en raytracing (miroir, métal, eau…). (v356) Non par défaut, enregistré sous
    /// `reflets_raytracing` : l'ancienne clé (`raytracing`, oui par défaut jusqu'en v355) n'est
    /// pas relue, chacun repart sans (demande du propriétaire : « désactive le raytracing par
    /// défaut »).
    pub raytracing: bool,
    /// (v201) Torches en lumières ponctuelles : autour de soi, chaque torche (et chaque bloc
    /// lumineux) éclaire comme une lumière ponctuelle de l'éditeur, au lieu de la lumière
    /// des blocs. Non par défaut.
    pub point_torches: bool,
    /// (v443) Rayons de lumière (paramètres graphiques) : les rayons dans l'air de toutes les
    /// lumières du jeu (rayons volumétriques des lumières posées, des lampes et des lyres,
    /// traits des lasers). Coupés : la lumière au sol, les ombres et le reste ne changent pas.
    /// Oui par défaut. `rayons_lumiere=true` ou `false`.
    pub light_rays: bool,
    /// (v443) Image sans déchirure (paramètres graphiques) : chaque image est montrée entière,
    /// au rafraîchissement suivant de l'écran, sans attendre ni plafonner les images par
    /// seconde (une image plus récente remplace celle qui attendait). Coupé : l'image est
    /// montrée tout de suite, même au milieu d'un rafraîchissement (la latence la plus basse,
    /// G-SYNC et FreeSync, mais l'image peut se couper en deux). Oui par défaut.
    /// `sans_dechirure=true` ou `false`.
    pub tear_free: bool,
    /// (v448) Échelle de rendu quand le jeu dessine sur la partie graphique intégrée au
    /// processeur (0,5 … 1), à part de `render_scale` : passer d'une carte à l'autre ne porte
    /// plus les 100 % de la carte dédiée sur l'intégrée (PC fixe de Viendax, 30 novembre : HD 630
    /// à 100 %, 35 images par seconde). 0,5 par défaut (« carte intégrée : échelle de rendu,
    /// anticrénelage allégé », « objectif 60 FPS minimum », Viendax, 5 décembre).
    /// `echelle_integree=0.5`.
    pub render_scale_igpu: f32,
    /// (v472) Le profil NVIDIA du jeu (« profil nvidia pour pc fixe », Viendax, 7 décembre) : le
    /// jeu l'écrit une fois, tout seul au lancement, quand les réglages généraux du pilote le
    /// brident : vide, jamais fait ; `ecrit` ; `refuse` (« Non » dans la fenêtre administrateur
    /// de Windows : plus jamais redemandé) ; `echec` (le pilote l'a refusé : pas redemandé non
    /// plus). `profil_nvidia=ecrit`.
    pub nvidia_profile: String,
    /// (v499) La façon de jouer (« une option pour pouvoir désactiver que le jeu change de
    /// mode clavier-souris / manette automatiquement, peu importe le device, et qu'on puisse
    /// facilement le choisir », Viendax, 12 décembre). `facon_de_jouer=auto` : le jeu suit ce
    /// qu'on touche en dernier ; `clavier`, `manette`, `tactile` : il y reste.
    pub play_style: PlayStyle,
    /// (v499) La manette : la vitesse de sa vue (0,2 à 3 ; 1 par défaut,
    /// `manette_sensibilite`), et haut et bas inversés (`manette_inverser`).
    pub pad_sensitivity: f32,
    pub pad_invert_y: bool,
    /// (v513) La vitesse de la vue au doigt : le joystick de droite et le doigt qui vise sur
    /// « tirer ». (v526) 0,3 à 3, 1 par défaut (`vitesse_vue_tactile`) : « la sensi tactile est
    /// 2 fois trop forte maintenant que tu as corrigé le joystick » (Viendax, 13 décembre). La
    /// v513 l'avait mise à 2 de base (« 2 fois plus rapide de base », quand le joystick suivait
    /// encore le pouce) ; une valeur gardée sous l'ancien nom (`vitesse_vue_doigt`, 0,5 à 4) est
    /// reprise divisée par deux : même réglage, la moitié de la vitesse. (v528) « La vitesse de
    /// déplacement du curseur sur tactile au joystick, augmente-la à 110 % » (Viendax, 13
    /// décembre) : 1,1 par défaut (`TOUCH_LOOK_DEFAULT`), gardée sous `vitesse_vue_au_doigt` ; un
    /// réglage de la v526 (`vitesse_vue_tactile`) est repris 10 % plus rapide.
    pub touch_look_speed: f32,
    /// (v517) L'aide à la visée au doigt et à la manette, en FPS (oui par défaut ;
    /// `aide_visee`) : « oui fais un truc sympa pas trop cheaté » (Viendax).
    pub aim_assist: bool,
    /// (v518) La taille des boutons tactiles (0,75 à 1,5 ; 1 de base ; `taille_boutons_doigt`).
    pub touch_button_size: f32,
    /// (v518) Gaucher : les commandes tactiles retournées de gauche à droite (`gaucher`).
    pub touch_left_handed: bool,
    /// (v520) Les boutons de la manette changés de place dans les commandes, en construction et
    /// en FPS : pour chaque bouton (dans l'ordre `PadButton::ALL` du jeu), celui dont il fait le
    /// travail (`manette_construction`, `manette_fps` ; de base, chacun le sien).
    pub pad_map_build: [u8; 16],
    pub pad_map_fps: [u8; 16],
    /// (v499) L'onglet FPS des réglages des touches a déjà été ouvert (sinon : une pastille
    /// rouge dessus, « pour qu'on voie bien qu'il y a deux menus »). `touches_fps_vues=true`.
    pub fps_keys_seen: bool,
    /// (v228) Dessiner avec la partie graphique intégrée au processeur plutôt qu'avec la carte
    /// la plus puissante (moins de chaleur et de batterie ; utile aussi quand l'écran est
    /// branché dessus). Non par défaut ; compte au prochain lancement.
    pub igpu: bool,
    /// (v231) Invisible pour ses amis (hors ligne pour eux, pas d'invitations). Non par
    /// défaut.
    pub invisible: bool,
    /// Échelle de rendu du monde (0,5 … 1) : en dessous de 1, le monde est calculé en plus
    /// petit puis reconstruit en pleine résolution par l'anticrénelage (plus de FPS).
    pub render_scale: f32,
    /// Limite d'images par seconde (0 = illimité) : moins de chauffe, FPS stables.
    pub fps_max: u32,
    /// Répartition du processeur : uniforme (tous les cœurs pour les tâches de fond, à basse
    /// priorité) ou réservée (cœurs dédiés au jeu et au pilote).
    pub cpu_uniform: bool,
    /// Plein écran (sans bordure) : Windows affiche l'image directement, sans passer par le
    /// compositeur du bureau (plus de FPS, moins de latence).
    pub fullscreen: bool,
    /// Volume général des sons (0..1).
    pub volume: f32,
    /// Sortie son choisie (nom du périphérique ; vide : celle par défaut du système).
    pub audio_out: String,
    /// Micro choisi (nom du périphérique ; vide : celui par défaut du système).
    pub audio_in: String,
    /// Volume du micro (gain appliqué à ce qu'on envoie : 0..2, 1 = tel quel).
    pub volume_mic: f32,
    /// Volume du son des écrans vidéo (0..1). (v213) 50 % par défaut, enregistré sous
    /// `volume_tele` ; l'ancienne clé `volume_screens` est relue une fois (son ancien
    /// défaut, 100 %, devient 50 %).
    pub volume_screens: f32,
    /// (v179) Menu du jeu ouvert : en solo, les vidéos des écrans se mettent en pause ; en
    /// ligne, leur son est coupé tant que le menu est ouvert. Non par défaut : elles
    /// continuent comme si de rien n'était.
    pub mute_screens_menu: bool,
    /// (v355) La fenêtre du jeu n'est plus au premier plan : ses bruitages se taisent (pas le
    /// tchat vocal, ni le son des écrans). Deux jeux ouverts sur le même PC (deux comptes)
    /// n'entendent ainsi que celui où l'on joue : les bruits de l'autre arrivent par la
    /// partie, de plus en plus bas avec la distance, au lieu de sonner comme les siens. Oui
    /// par défaut. `couper_arriere_plan=true`.
    pub mute_background: bool,
    /// Volume du tchat vocal entrant (0..2, 1 = tel quel).
    pub volume_voice: f32,
    /// (v234) Volume de la météo : pluie et tonnerre (0..1, × le volume du jeu).
    pub volume_weather: f32,
    /// Adresse du relais (comptes, liste des parties).
    pub relay: String,
    /// Au menu, ce jeu peut servir de garant indépendant pour les parties des autres.
    pub garant: bool,
    /// Quand ce jeu héberge le relais d'une région, d'une province ou un relais de secours,
    /// les joueurs servis le joignent-ils en direct (ils voient son adresse IP) ? (v280)
    /// `hote_direct=true` dans `options.txt`. (v301) Sans la ligne, `auto` ou `false` :
    /// non, l'hôte reste anonyme, joint par des passeurs (`minelib_p2p::passeur`) et, s'il
    /// n'y en a pas, par les serveurs relais publics d'iroh. (La v297 le mettait en direct
    /// d'elle-même quand sa box était ouverte.) (v313) Le réglage vaut aussi pour le nœud du
    /// jeu lui-même (`minelib_p2p::Node::start_game`) : sans `true`, il n'ouvre aucun lien
    /// direct, ni comme joueur ni comme relais, et ne montre donc son adresse IP à personne.
    pub host_direct: Option<bool>,
    /// (v427) Entre les PC d'une même maison : par le réseau (`false`, par défaut : comme pour
    /// un joueur du dehors, par des tunnels chiffrés, personne ne voit l'adresse IP d'un
    /// autre), ou en local (`true` : les relais s'annoncent sur le réseau local et s'y
    /// joignent en direct ; les PC de la maison voient leurs adresses IP locales).
    /// `reseau_local=true` ou `false` (Paramètres avancés).
    pub local_network: bool,
    /// (v445) Casque Bluetooth relié à deux appareils : au lancement du jeu (et quand on le met
    /// à oui), sa liaison avec le PC est coupée puis refaite, et le casque joue alors le son du
    /// PC plutôt que celui de l'autre appareil (voir `casque` dans le jeu). Non par défaut.
    /// `casque_bt_prioritaire=true` (Paramètres → Son).
    pub bt_first: bool,
    /// (v298) Invitation reçue d'un ami : la ligne de son fichier `invitation.txt` (nœud et
    /// clé de son relais). Ce relais est joint directement, sans la liste du DHT.
    pub invitation: String,
    /// (v307) Le joueur partage-t-il son journal réseau (lignes sans pseudo ni adresse)
    /// avec le relais auquel il est connecté ? Rien : pas encore demandé (la question est
    /// posée une fois, au menu d'accueil). `journal_reseau=true` ou `false`.
    pub share_netlog: Option<bool>,
    /// (v307) Quand ce PC est le relais : recevoir les journaux réseau des joueurs qui les
    /// partagent, dans `journaux_reseau.txt` (paramètres avancés). `recevoir_journaux=true`.
    pub receive_netlogs: bool,
    /// (Dépôt) Quand ce PC est le relais : va-t-il poser les objets scellés des comptes chez
    /// les gardiens du dehors (des relais Nostr publics), et y chercher ceux qu'il n'a pas ?
    /// `depot_dehors=true` (par défaut) ou `false`.
    pub depot_outside: bool,
    /// (v349) Quand ce PC est le relais : la place de ses mondes, en Mo (registre, réglages,
    /// sacs, et (v350) copies des mondes endormis). Au-delà, des mondes endormis depuis au moins
    /// 30 jours sont oubliés. `place_mondes_mo=1000` (v350 ; 256 en v349).
    pub world_space_mb: u32,
    /// (v352) Cartes partagées : la place des cartes que ce jeu garde et sert aux autres
    /// joueurs, en Mo (0 : il n'en sert aucune), et son débit d'envoi au plus, en Ko/s (0 :
    /// sans limite). `partage_cartes_mo=1000`, `partage_cartes_ko=64`.
    pub map_share_mb: u32,
    pub map_share_kbps: u32,
    /// (v308) Ce jeu sert-il de passeur (il porte des paquets chiffrés d'autres joueurs, et
    /// montre son adresse IP à ceux à qui il les remet) ? Rien : pas encore demandé (la
    /// question est posée une fois, au menu d'accueil). `passeur=true` ou `false`.
    pub passeur: Option<bool>,
    /// Clé du relais retenue au premier contact (hexadécimal, vide = pas encore).
    pub relay_key: String,
    /// Dernier pseudo utilisé (prérempli à la connexion).
    pub pseudo: String,
    /// Couleur préférée en FPS (0 à 4 : vert, jaune, orange, bleu, violet ; 255 : aucune).
    pub fps_color: u8,
    /// (v340) Format choisi dans Multijoueur → FPS (« Équipe »), en joueurs par équipe : 1, 2,
    /// 3, 4, 5 ou 10. `equipe_fps=5`.
    pub fps_team: u8,
    /// Langue de l'interface (code : « fr », « en »…).
    pub language: String,
    /// (v370) Palier du contenu choisi (`palier=tout_public`, `12` ou `18`) : (v379) 12 ans par
    /// défaut ; le contrôle parental de la machine peut le borner (voir `parental` du jeu).
    pub palier: String,
}

/// Sensibilité par défaut de Counter-Strike 2.
pub const DEFAULT_SENSITIVITY: f32 = 1.25;
/// (v526) La vitesse de la vue au doigt (`Options::touch_look_speed`) : de tant à tant (1 par
/// défaut).
pub const TOUCH_LOOK_MIN: f32 = 0.3;
pub const TOUCH_LOOK_MAX: f32 = 3.0;
/// (v528) La vitesse de la vue au doigt de base : 110 % de celle de la v526.
pub const TOUCH_LOOK_DEFAULT: f32 = 1.1;
pub const MIN_SENSITIVITY: f32 = 0.01;
pub const MAX_SENSITIVITY: f32 = 20.0;

impl Default for Options {
    fn default() -> Self {
        Self {
            resource_pack: DEFAULT_PACK.into(),
            render_distance: 10,
            low_latency: false,
            sensitivity: DEFAULT_SENSITIVITY,
            sensitivity_fps: DEFAULT_SENSITIVITY,
            fps_color: 255,
            fps_team: 5,
            language: "fr".into(),
            palier: "12".into(),
            raytracing: false,
            point_torches: false,
            light_rays: true,
            tear_free: true,
            render_scale_igpu: IGPU_SCALE,
            nvidia_profile: String::new(),
            play_style: PlayStyle::Auto,
            pad_sensitivity: 1.0,
            pad_invert_y: false,
            touch_look_speed: TOUCH_LOOK_DEFAULT,
            aim_assist: true,
            touch_button_size: 1.0,
            touch_left_handed: false,
            pad_map_build: PAD_MAP_BASE,
            pad_map_fps: PAD_MAP_BASE,
            fps_keys_seen: false,
            igpu: false,
            invisible: false,
            render_scale: 1.0,
            fps_max: 0,
            cpu_uniform: true,
            fullscreen: false,
            volume: 0.6,
            audio_out: String::new(),
            audio_in: String::new(),
            volume_mic: 1.0,
            volume_screens: 0.5,
            mute_screens_menu: false,
            mute_background: true,
            volume_voice: 1.0,
            volume_weather: 1.0,
            relay: "auto".into(),
            garant: true,
            host_direct: None,
            local_network: false,
            bt_first: false,
            invitation: String::new(),
            share_netlog: None,
            receive_netlogs: false,
            depot_outside: true,
            world_space_mb: 1000,
            map_share_mb: 1000,
            map_share_kbps: 64,
            passeur: None,
            relay_key: String::new(),
            pseudo: String::new(),
        }
    }
}

impl Options {
    pub fn load(path: &Path) -> Self {
        let mut o = Self::default();
        if let Ok(text) = fs::read_to_string(path) {
            let kv = parse_kv(&text);
            if let Some(p) = kv.get("resource_pack") {
                o.resource_pack = p.clone();
            }
            if let Some(v) = kv
                .get("render_distance")
                .and_then(|v| v.parse::<i32>().ok())
            {
                o.render_distance = v.clamp(2, 64);
            }
            if let Some(v) = kv.get("reflex") {
                o.low_latency = v == "true";
            }
            if let Some(v) = kv.get("reflets_raytracing") {
                o.raytracing = v == "true";
            }
            if let Some(v) = kv.get("torches_ponctuelles") {
                o.point_torches = v == "true";
            }
            if let Some(v) = kv.get("rayons_lumiere") {
                o.light_rays = v != "false";
            }
            if let Some(v) = kv.get("sans_dechirure") {
                o.tear_free = v != "false";
            }
            if let Some(v) = kv
                .get("echelle_integree")
                .and_then(|v| v.parse::<f32>().ok())
            {
                o.render_scale_igpu = v.clamp(0.5, 1.0);
            }
            // (v472) Seulement une des valeurs connues : le reste, comme jamais fait.
            if let Some(v) = kv
                .get("profil_nvidia")
                .filter(|v| NVIDIA_PROFILE_STATES.contains(&v.as_str()))
            {
                o.nvidia_profile = v.clone();
            }
            if let Some(v) = kv.get("facon_de_jouer") {
                o.play_style = PlayStyle::from_key(v);
            }
            if let Some(v) = kv
                .get("manette_sensibilite")
                .and_then(|v| v.parse::<f32>().ok())
            {
                o.pad_sensitivity = v.clamp(0.2, 3.0);
            }
            if let Some(v) = kv.get("manette_inverser") {
                o.pad_invert_y = v == "true";
            }
            let lu = |cle: &str| kv.get(cle).and_then(|v| v.parse::<f32>().ok());
            if let Some(v) = lu("vitesse_vue_au_doigt") {
                o.touch_look_speed = v.clamp(TOUCH_LOOK_MIN, TOUCH_LOOK_MAX);
            } else if let Some(v) = lu("vitesse_vue_tactile") {
                // (v528) Le réglage de la v526 : 10 % plus rapide.
                o.touch_look_speed = (v * 1.1).clamp(TOUCH_LOOK_MIN, TOUCH_LOOK_MAX);
            } else if let Some(v) = lu("vitesse_vue_doigt") {
                // (v526) L'ancien réglage, à 2 de base : la moitié ; (v528) puis 10 % de plus.
                o.touch_look_speed = (v / 2.0 * 1.1).clamp(TOUCH_LOOK_MIN, TOUCH_LOOK_MAX);
            }
            if let Some(v) = kv.get("aide_visee") {
                o.aim_assist = v != "false";
            }
            if let Some(v) = kv
                .get("taille_boutons_doigt")
                .and_then(|v| v.parse::<f32>().ok())
            {
                o.touch_button_size = v.clamp(0.75, 1.5);
            }
            if let Some(v) = kv.get("gaucher") {
                o.touch_left_handed = v == "true";
            }
            if let Some(m) = kv.get("manette_construction").and_then(|v| pad_map_lue(v)) {
                o.pad_map_build = m;
            }
            if let Some(m) = kv.get("manette_fps").and_then(|v| pad_map_lue(v)) {
                o.pad_map_fps = m;
            }
            if let Some(v) = kv.get("touches_fps_vues") {
                o.fps_keys_seen = v == "true";
            }
            if let Some(v) = kv.get("carte_integree") {
                o.igpu = v == "true";
            }
            if let Some(v) = kv.get("invisible") {
                o.invisible = v == "true";
            }
            if let Some(v) = kv.get("fullscreen") {
                o.fullscreen = v == "true";
            }
            if let Some(v) = kv.get("cpu_sharing") {
                o.cpu_uniform = v != "reserved";
            }
            if let Some(v) = kv.get("fps_max").and_then(|v| v.parse::<u32>().ok()) {
                o.fps_max = if v == 0 { 0 } else { v.clamp(30, 1000) };
            }
            if let Some(v) = kv.get("render_scale").and_then(|v| v.parse::<f32>().ok()) {
                o.render_scale = v.clamp(0.5, 1.0);
            }
            if let Some(v) = kv.get("relay").filter(|v| !v.trim().is_empty()) {
                o.relay = v.trim().to_string();
            }
            if let Some(v) = kv.get("garant") {
                o.garant = v != "false";
            }
            if let Some(v) = kv.get("hote_direct") {
                o.host_direct = match v.as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                };
            }
            if let Some(v) = kv.get("reseau_local") {
                o.local_network = v == "true";
            }
            if let Some(v) = kv.get("casque_bt_prioritaire") {
                o.bt_first = v == "true";
            }
            if let Some(v) = kv.get("invitation") {
                o.invitation = v.trim().to_string();
            }
            if let Some(v) = kv.get("journal_reseau") {
                o.share_netlog = match v.as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                };
            }
            if let Some(v) = kv.get("recevoir_journaux") {
                o.receive_netlogs = v == "true";
            }
            if let Some(v) = kv.get("depot_dehors") {
                o.depot_outside = v != "false";
            }
            if let Some(v) = kv
                .get("place_mondes_mo")
                .and_then(|v| v.parse::<u32>().ok())
            {
                o.world_space_mb = v.max(1);
            }
            if let Some(v) = kv
                .get("partage_cartes_mo")
                .and_then(|v| v.parse::<u32>().ok())
            {
                o.map_share_mb = v;
            }
            if let Some(v) = kv
                .get("partage_cartes_ko")
                .and_then(|v| v.parse::<u32>().ok())
            {
                o.map_share_kbps = v;
            }
            if let Some(v) = kv.get("passeur") {
                o.passeur = match v.as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => None,
                };
            }
            if let Some(v) = kv.get("relay_key") {
                o.relay_key = v.trim().to_string();
            }
            if let Some(v) = kv.get("pseudo") {
                o.pseudo = v.trim().to_string();
            }
            if let Some(v) = kv.get("volume").and_then(|v| v.parse::<f32>().ok()) {
                o.volume = v.clamp(0.0, 1.0);
            }
            if let Some(v) = kv.get("audio_out") {
                o.audio_out = v.trim().to_string();
            }
            if let Some(v) = kv.get("audio_in") {
                o.audio_in = v.trim().to_string();
            }
            if let Some(v) = kv.get("volume_mic").and_then(|v| v.parse::<f32>().ok()) {
                o.volume_mic = v.clamp(0.0, 2.0);
            }
            if let Some(v) = kv.get("volume_tele").and_then(|v| v.parse::<f32>().ok()) {
                o.volume_screens = v.clamp(0.0, 1.0);
            } else if let Some(v) = kv.get("volume_screens").and_then(|v| v.parse::<f32>().ok()) {
                // (v213) Avant : 100 % par défaut. Un réglage laissé au défaut passe au
                // nouveau défaut ; un réglage choisi est gardé.
                o.volume_screens = if v >= 0.999 { 0.5 } else { v.clamp(0.0, 1.0) };
            }
            if let Some(v) = kv.get("mute_screens_menu") {
                o.mute_screens_menu = v == "true";
            }
            if let Some(v) = kv.get("couper_arriere_plan") {
                o.mute_background = v != "false";
            }
            if let Some(v) = kv.get("volume_voice").and_then(|v| v.parse::<f32>().ok()) {
                o.volume_voice = v.clamp(0.0, 2.0);
            }
            if let Some(v) = kv.get("volume_meteo").and_then(|v| v.parse::<f32>().ok()) {
                o.volume_weather = v.clamp(0.0, 1.0);
            }
            if let Some(v) = kv.get("sensitivity").and_then(|v| v.parse::<f32>().ok()) {
                o.sensitivity = v.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY);
                o.sensitivity_fps = o.sensitivity;
            }
            if let Some(v) = kv
                .get("sensitivity_fps")
                .and_then(|v| v.parse::<f32>().ok())
            {
                o.sensitivity_fps = v.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY);
            }
            if let Some(v) = kv.get("fps_color").and_then(|v| v.parse::<u8>().ok()) {
                o.fps_color = if v < 5 { v } else { 255 };
            }
            if let Some(v) = kv.get("equipe_fps").and_then(|v| v.parse::<u8>().ok()) {
                if [1, 2, 3, 4, 5, 10].contains(&v) {
                    o.fps_team = v;
                }
            }
            if let Some(v) = kv.get("language") {
                let v = v.trim();
                if !v.is_empty() && v.len() <= 8 {
                    o.language = v.to_string();
                }
            }
            if let Some(v) = kv.get("palier") {
                if matches!(v.as_str(), "tout_public" | "12" | "18") {
                    o.palier = v.clone();
                }
            }
        }
        o
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        fs::write(
            path,
            format!(
                "resource_pack={}\nrender_distance={}\nreflex={}\nsensitivity={}\nreflets_raytracing={}\nrender_scale={}\ncpu_sharing={}\nfullscreen={}\nvolume={}\naudio_out={}\naudio_in={}\nvolume_mic={}\nvolume_tele={}\nvolume_voice={}\nfps_max={}\nrelay={}\nrelay_key={}\npseudo={}\ngarant={}\nsensitivity_fps={}\nfps_color={}\nlanguage={}\nmute_screens_menu={}\ntorches_ponctuelles={}\ncarte_integree={}\ninvisible={}\nvolume_meteo={}\nhote_direct={}\ninvitation={}\njournal_reseau={}\nrecevoir_journaux={}\npasseur={}\nequipe_fps={}\nplace_mondes_mo={}\npartage_cartes_mo={}\npartage_cartes_ko={}\ncouper_arriere_plan={}\npalier={}\ndepot_dehors={}\nreseau_local={}\nrayons_lumiere={}\nsans_dechirure={}\ncasque_bt_prioritaire={}\nechelle_integree={}\nprofil_nvidia={}\nfacon_de_jouer={}\nmanette_sensibilite={}\nmanette_inverser={}\ntouches_fps_vues={}\nvitesse_vue_au_doigt={}\naide_visee={}\ntaille_boutons_doigt={}\ngaucher={}\nmanette_construction={}\nmanette_fps={}\n",
                self.resource_pack, self.render_distance, self.low_latency, self.sensitivity, self.raytracing, self.render_scale, if self.cpu_uniform { "uniform" } else { "reserved" }, self.fullscreen,
                self.volume,
                self.audio_out.replace('\n', " "),
                self.audio_in.replace('\n', " "),
                self.volume_mic,
                self.volume_screens,
                self.volume_voice,
                self.fps_max,
                self.relay,
                self.relay_key,
                self.pseudo,
                self.garant,
                self.sensitivity_fps,
                self.fps_color,
                self.language,
                self.mute_screens_menu,
                self.point_torches,
                self.igpu,
                self.invisible,
                self.volume_weather,
                match self.host_direct {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "auto",
                },
                self.invitation.replace('\n', " "),
                match self.share_netlog {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "demander",
                },
                self.receive_netlogs,
                match self.passeur {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "demander",
                },
                self.fps_team,
                self.world_space_mb,
                self.map_share_mb,
                self.map_share_kbps,
                self.mute_background,
                self.palier,
                self.depot_outside,
                self.local_network,
                self.light_rays,
                self.tear_free,
                self.bt_first,
                self.render_scale_igpu,
                self.nvidia_profile,
                self.play_style.key(),
                self.pad_sensitivity,
                self.pad_invert_y,
                self.fps_keys_seen,
                self.touch_look_speed,
                self.aim_assist,
                self.touch_button_size,
                self.touch_left_handed,
                pad_map_ecrite(&self.pad_map_build),
                pad_map_ecrite(&self.pad_map_fps),
            ),
        )?;
        Ok(())
    }
}

/// Lit un fichier `clé=valeur` (les lignes vides et `#` sont ignorées).
pub fn parse_kv(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

// ---------------------------------------------------------------- packs

#[derive(Clone, Debug, PartialEq)]
pub struct PackInfo {
    /// Nom affiché et enregistré dans les options (nom du dossier ou du zip sans extension).
    pub name: String,
    pub path: PathBuf,
}

/// Packs présents dans `resourcepacks/` (dossiers et .zip), triés par nom.
pub fn list_packs(dir: &Path) -> Vec<PackInfo> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let path = e.path();
            let file = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                out.push(PackInfo { name: file, path });
            } else if file.to_lowercase().ends_with(".zip") {
                out.push(PackInfo {
                    name: file[..file.len() - 4].to_owned(),
                    path,
                });
            }
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Image RGBA 8 bits.
#[derive(Clone, Debug)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// (v490) Le logo du jeu en petit (128 × 128, fond transparent ; `assets/logo/minelib_jeu.png`,
/// réduit de celui du lanceur) : pour l'écran de chargement du jeu.
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/minelib_jeu.png");

/// (v490) Voir `LOGO_PNG`.
pub fn logo() -> Option<Rgba> {
    let img = image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png).ok()?;
    let img = img.to_rgba8();
    Some(Rgba {
        width: img.width(),
        height: img.height(),
        data: img.into_raw(),
    })
}

impl Rgba {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.data[i],
            self.data[i + 1],
            self.data[i + 2],
            self.data[i + 3],
        ]
    }

    /// Agrandit/réduit au plus proche voisin (textures pixel art).
    pub fn resize_nearest(&self, w: u32, h: u32) -> Rgba {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&self.pixel(x * self.width / w, y * self.height / h));
            }
        }
        Rgba {
            width: w,
            height: h,
            data,
        }
    }

    /// Damier magenta/noir : texture manquante.
    pub fn missing(size: u32) -> Rgba {
        let mut data = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let on = (x * 2 / size + y * 2 / size).is_multiple_of(2);
                data.extend_from_slice(if on {
                    &[255, 0, 255, 255]
                } else {
                    &[0, 0, 0, 255]
                });
            }
        }
        Rgba {
            width: size,
            height: size,
            data,
        }
    }
}

enum Source {
    Dir(PathBuf),
    Zip(HashMap<String, Vec<u8>>),
}

/// Pack de ressources ouvert : accès aux fichiers par chemin relatif (`textures/blocks/stone.png`).
/// Un fichier absent du pack est pris dans le pack par défaut (un pack peut ne remplacer
/// que quelques textures).
pub struct ResourcePack {
    pub name: String,
    source: Source,
    fallback: bool,
}

/// Pack par défaut décodé une seule fois.
fn default_pack() -> Option<&'static ResourcePack> {
    static PACK: OnceLock<Option<ResourcePack>> = OnceLock::new();
    PACK.get_or_init(|| {
        read_zip(DEFAULT_PACK_ZIP).ok().map(|f| ResourcePack {
            name: DEFAULT_PACK.into(),
            source: Source::Zip(f),
            fallback: false,
        })
    })
    .as_ref()
}

impl ResourcePack {
    pub fn open(info: &PackInfo) -> Result<Self> {
        let source = if info.path.is_dir() {
            // Pack « à plat » ou avec un sous-dossier unique contenant textures/.
            let mut root = info.path.clone();
            if !root.join("textures").exists() {
                if let Some(sub) = fs::read_dir(&root)?
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.join("textures").is_dir())
                {
                    root = sub;
                }
            }
            Source::Dir(root)
        } else {
            let bytes = fs::read(&info.path)
                .with_context(|| format!("lecture de {}", info.path.display()))?;
            Source::Zip(read_zip(&bytes)?)
        };
        Ok(Self {
            name: info.name.clone(),
            source,
            fallback: true,
        })
    }

    /// Le pack fourni avec le jeu, lu directement depuis l'exécutable.
    pub fn builtin() -> Result<Self> {
        Ok(Self {
            name: DEFAULT_PACK.into(),
            source: Source::Zip(read_zip(DEFAULT_PACK_ZIP)?),
            fallback: false,
        })
    }

    pub fn read(&self, rel: &str) -> Option<Vec<u8>> {
        self.read_own(rel).or_else(|| {
            if self.fallback {
                default_pack()?.read(rel)
            } else {
                None
            }
        })
    }

    /// Fichier du pack lui-même, sans repli.
    fn read_own(&self, rel: &str) -> Option<Vec<u8>> {
        match &self.source {
            Source::Dir(root) => fs::read(root.join(rel)).ok(),
            Source::Zip(files) => files.get(rel).cloned(),
        }
    }

    fn decode(&self, rel: &str, bytes: Vec<u8>) -> Option<Rgba> {
        match image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) {
            Ok(img) => {
                let img = img.to_rgba8();
                Some(Rgba {
                    width: img.width(),
                    height: img.height(),
                    data: img.into_raw(),
                })
            }
            Err(e) => {
                log::warn!("{rel} : image illisible ({e})");
                None
            }
        }
    }

    fn image_own(&self, rel: &str) -> Option<Rgba> {
        let bytes = self.read_own(rel)?;
        self.decode(rel, bytes)
    }

    /// Texture de bloc par son nom Minelib (`planks_oak`…). Cherche dans le pack :
    /// `textures/blocks/<nom>` (packs à l'ancienne, Minecraft ≤ 1.12), puis le nom moderne
    /// `textures/block/<nom>` (Minecraft 1.13+, ex. `oak_planks`), en teintant les textures
    /// grises de Minecraft (herbe, feuillage, eau) ; à défaut, le pack par défaut.
    pub fn block_image(&self, name: &str) -> Option<Rgba> {
        if let Some(mut img) = self.image_own(&format!("textures/blocks/{name}.png")) {
            // Feuillage, herbe, eau en gris dans le pack : teinte de Minecraft.
            if let Some(color) = biome_tint(name) {
                if is_grayscale(&img) {
                    tint_gray(&mut img, color);
                }
            }
            return Some(img);
        }
        for modern in modern_names(name) {
            if let Some(img) = self.modern_block(name, &modern) {
                return Some(img);
            }
        }
        if self.fallback {
            return default_pack()?.block_image(name);
        }
        None
    }

    /// (v165) Image d'un objet (pas un bloc) par son nom de Minecraft : `textures/items/<nom>`
    /// (packs à l'ancienne), puis `textures/item/<nom>` (1.13+) ; à défaut, le pack par
    /// défaut.
    pub fn item_image(&self, name: &str) -> Option<Rgba> {
        let own = self
            .image_own(&format!("textures/items/{name}.png"))
            .or_else(|| self.image_own(&format!("textures/item/{name}.png")));
        match own {
            Some(img) => Some(img),
            None if self.fallback => default_pack()?.item_image(name),
            None => None,
        }
    }

    fn modern_block(&self, name: &str, modern: &str) -> Option<Rgba> {
        // Noms modernes dans `textures/block/` (Minecraft 1.13+) ou dans `textures/blocks/`
        // (packs libres qui gardent l'ancien dossier, comme VoxelArt Libre v3).
        let mut img = self
            .image_own(&format!("textures/block/{modern}.png"))
            .or_else(|| self.image_own(&format!("textures/blocks/{modern}.png")))?;
        // Côté de l'herbe : la bande verte est une surcouche grise à teinter.
        if modern == "grass_block_side" {
            let overlay = self
                .image_own("textures/block/grass_block_side_overlay.png")
                .or_else(|| self.image_own("textures/blocks/grass_block_side_overlay.png"));
            if let Some(mut over) = overlay {
                tint(&mut over, GRASS_TINT);
                if over.width == img.width && over.height == img.height {
                    blend_over(&mut img, &over);
                }
            }
            return Some(img);
        }
        if let Some(color) = biome_tint(name) {
            if is_grayscale(&img) {
                tint_gray(&mut img, color);
            }
        }
        Some(img)
    }

    /// Image PNG du pack (ou du pack par défaut), décodée en RGBA.
    pub fn image(&self, rel: &str) -> Option<Rgba> {
        let bytes = self.read(rel)?;
        self.decode(rel, bytes)
    }

    /// Image d'interface (`textures/gui/<nom>.png`) ; pour un pack Minecraft 1.20+, les
    /// équivalents de `gui/sprites/` (cœurs…) ; à défaut, celle du pack par défaut.
    pub fn gui_image(&self, name: &str) -> Option<Rgba> {
        if let Some(img) = self.image_own(&format!("textures/gui/{name}.png")) {
            return Some(img);
        }
        let modern = match name {
            "icons/health_full" => Some("sprites/hud/heart/full"),
            "icons/health_half" => Some("sprites/hud/heart/half"),
            "icons/health_empty" => Some("sprites/hud/heart/container"),
            "crosshair" => Some("sprites/hud/crosshair"),
            "hotbar_selected" => Some("sprites/hud/hotbar_selection"),
            "button" => Some("sprites/widget/button"),
            "button_hover" => Some("sprites/widget/button_highlighted"),
            "button_disabled" => Some("sprites/widget/button_disabled"),
            _ => None,
        };
        if let Some(img) = modern.and_then(|m| self.image_own(&format!("textures/gui/{m}.png"))) {
            return Some(img);
        }
        self.image(&format!("textures/gui/{name}.png"))
    }

    /// Nombre de textures de blocs que le pack fournit lui-même (diagnostic).
    pub fn own_block_textures(&self, names: &[&str]) -> usize {
        names
            .iter()
            .filter(|n| {
                self.read_own(&format!("textures/blocks/{n}.png")).is_some()
                    || modern_names(n).iter().any(|m| {
                        self.read_own(&format!("textures/block/{m}.png")).is_some()
                            || self.read_own(&format!("textures/blocks/{m}.png")).is_some()
                    })
            })
            .count()
    }
}

// ---------------------------------------------------------------- packs Minecraft modernes

/// Couleurs de biome par défaut (plaines) pour les textures grises de Minecraft.
const GRASS_TINT: [u8; 3] = [145, 189, 89];
const FOLIAGE_TINT: [u8; 3] = [119, 171, 47];
const WATER_TINT: [u8; 3] = [63, 118, 228];

fn biome_tint(name: &str) -> Option<[u8; 3]> {
    Some(match name {
        "grass_top"
        | "tallgrass"
        | "fern"
        | "double_plant_grass_bottom"
        | "double_plant_grass_top"
        | "double_plant_fern_bottom"
        | "double_plant_fern_top" => GRASS_TINT,
        "leaves_spruce" | "leaves_spruce_opaque" => [97, 153, 97],
        "leaves_birch" | "leaves_birch_opaque" => [128, 167, 85],
        "water_still" | "water_flow" => WATER_TINT,
        // (v179) Feuilles de palétuvier : grises dans les packs, teintées par le jeu.
        "mangrove_leaves" => [141, 177, 39],
        n if n.starts_with("leaves_") || n == "vine" || n == "waterlily" => FOLIAGE_TINT,
        _ => return None,
    })
}

/// Texture surtout grise (à teinter comme Minecraft) : au moins 60 % des pixels visibles
/// sans couleur. Les feuilles de jungle ont des fruits jaunes (≈ 12 % des pixels) : la
/// moyenne seule les faisait passer pour colorées et elles restaient grises.
/// Pixel « sans couleur » : gris pur, ou gris chaud peu saturé (base sépia de Pixel
/// Perfection, utilisée par VoxelArt Libre v3), à teinter comme du gris.
fn gray_px(px: &[u8]) -> bool {
    let (hi, lo) = (
        px[0].max(px[1]).max(px[2]) as u32,
        px[0].min(px[1]).min(px[2]) as u32,
    );
    hi - lo < 12 || (hi - lo) * 100 < hi * 25
}

fn is_grayscale(img: &Rgba) -> bool {
    let (mut gray, mut n) = (0u64, 0u64);
    for px in img.data.chunks_exact(4).filter(|p| p[3] > 0) {
        if gray_px(px) {
            gray += 1;
        }
        n += 1;
    }
    n > 0 && gray * 10 >= n * 6
}

/// Teinte seulement les pixels gris : les détails déjà colorés du pack (fruits jaunes des
/// feuilles de jungle, fleurs…) gardent leur couleur.
fn tint_gray(img: &mut Rgba, c: [u8; 3]) {
    for px in img.data.chunks_exact_mut(4) {
        if gray_px(px) {
            // Luminosité du pixel × teinte (une base sépia ne doit pas brunir le vert).
            let l = (px[0] as u32 + px[1] as u32 + px[2] as u32) / 3;
            for k in 0..3 {
                px[k] = (l * c[k] as u32 / 255) as u8;
            }
        }
    }
}

fn tint(img: &mut Rgba, c: [u8; 3]) {
    for px in img.data.chunks_exact_mut(4) {
        for k in 0..3 {
            px[k] = (px[k] as u32 * c[k] as u32 / 255) as u8;
        }
    }
}

fn blend_over(dst: &mut Rgba, src: &Rgba) {
    for (d, s) in dst.data.chunks_exact_mut(4).zip(src.data.chunks_exact(4)) {
        let a = s[3] as u32;
        for k in 0..3 {
            d[k] = ((s[k] as u32 * a + d[k] as u32 * (255 - a)) / 255) as u8;
        }
    }
}

const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "silver",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

fn modern_color(c: &str) -> &str {
    if c == "silver" {
        "light_gray"
    } else {
        c
    }
}

fn modern_wood(w: &str) -> &str {
    if w == "big_oak" {
        "dark_oak"
    } else {
        w
    }
}

/// Noms possibles d'une texture Minelib/1.12 dans un pack Minecraft 1.13+ (du plus probable
/// au moins probable). Le nom identique est toujours essayé en dernier.
pub fn modern_names(name: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let n = name.strip_suffix("_opaque").unwrap_or(name);
    let fixed: &[(&str, &[&str])] = &[
        ("grass_top", &["grass_block_top"]),
        ("grass_side", &["grass_block_side"]),
        ("stone_granite", &["granite"]),
        ("stone_granite_smooth", &["polished_granite"]),
        ("stone_diorite", &["diorite"]),
        ("stone_diorite_smooth", &["polished_diorite"]),
        ("stone_andesite", &["andesite"]),
        ("stone_andesite_smooth", &["polished_andesite"]),
        ("stonebrick", &["stone_bricks"]),
        ("stonebrick_mossy", &["mossy_stone_bricks"]),
        ("stonebrick_cracked", &["cracked_stone_bricks"]),
        ("stonebrick_carved", &["chiseled_stone_bricks"]),
        ("cobblestone_mossy", &["mossy_cobblestone"]),
        ("brick", &["bricks"]),
        ("hardened_clay", &["terracotta"]),
        ("sandstone_normal", &["sandstone"]),
        ("sandstone_carved", &["chiseled_sandstone"]),
        ("sandstone_smooth", &["cut_sandstone"]),
        ("red_sandstone_normal", &["red_sandstone"]),
        ("red_sandstone_carved", &["chiseled_red_sandstone"]),
        ("red_sandstone_smooth", &["cut_red_sandstone"]),
        (
            "quartz_block_lines",
            &["quartz_pillar_side", "quartz_pillar"],
        ),
        ("quartz_block_lines_top", &["quartz_pillar_top"]),
        ("quartz_block_chiseled", &["chiseled_quartz_block"]),
        ("quartz_block_chiseled_top", &["chiseled_quartz_block_top"]),
        ("stone_slab_top", &["smooth_stone"]),
        ("stone_slab_side", &["smooth_stone_slab_side"]),
        ("prismarine_rough", &["prismarine"]),
        ("prismarine_dark", &["dark_prismarine"]),
        ("hellrock", &["netherrack"]),
        ("hellrock_brick", &["nether_bricks", "hell_bricks"]),
        ("ash_sand", &["soul_sand"]),
        ("energy_block", &["redstone_block"]),
        ("energy_lamp_on", &["redstone_lamp_on"]),
        ("energy_lamp_off", &["redstone_lamp", "energy_lamp"]),
        ("dirt_podzol_top", &["podzol_top"]),
        ("dirt_podzol_side", &["podzol_side"]),
        ("torch_on", &["torch"]),
        ("tallgrass", &["short_grass", "grass"]),
        ("deadbush", &["dead_bush"]),
        ("flower_rose", &["poppy"]),
        ("flower_dandelion", &["dandelion"]),
        ("flower_houstonia", &["azure_bluet"]),
        ("flower_blue_orchid", &["blue_orchid"]),
        ("flower_allium", &["allium"]),
        ("flower_oxeye_daisy", &["oxeye_daisy"]),
        ("flower_tulip_red", &["red_tulip"]),
        ("flower_tulip_orange", &["orange_tulip"]),
        ("flower_tulip_white", &["white_tulip"]),
        ("flower_tulip_pink", &["pink_tulip"]),
        ("double_plant_grass_bottom", &["tall_grass_bottom"]),
        ("double_plant_grass_top", &["tall_grass_top"]),
        ("double_plant_fern_bottom", &["large_fern_bottom"]),
        ("double_plant_fern_top", &["large_fern_top"]),
        ("double_plant_syringa_bottom", &["lilac_bottom"]),
        ("double_plant_syringa_top", &["lilac_top"]),
        ("double_plant_paeonia_bottom", &["peony_bottom"]),
        ("double_plant_paeonia_top", &["peony_top"]),
        ("double_plant_rose_bottom", &["rose_bush_bottom"]),
        ("double_plant_rose_top", &["rose_bush_top"]),
        ("double_plant_sunflower_bottom", &["sunflower_bottom"]),
        ("double_plant_sunflower_front", &["sunflower_front"]),
        ("mushroom_red", &["red_mushroom"]),
        ("mushroom_brown", &["brown_mushroom"]),
        ("reeds", &["sugar_cane"]),
        ("wheat_stage_7", &["wheat_stage7"]),
        ("waterlily", &["lily_pad"]),
        ("web", &["cobweb"]),
        ("trapdoor", &["oak_trapdoor"]),
        ("door_wood_lower", &["oak_door_bottom"]),
        ("door_wood_upper", &["oak_door_top"]),
        ("hay_block_side", &["hay_block_side"]),
        ("pumpkin_face_on", &["jack_o_lantern"]),
        ("noteblock", &["note_block"]),
        ("slime", &["slime_block"]),
        ("dispenser_front_horizontal", &["dispenser_front"]),
        ("rail_normal", &["rail"]),
        ("repeater_off", &["repeater"]),
        ("comparator_off", &["comparator"]),
        ("anvil_base", &["anvil"]),
        ("farmland_dry", &["farmland"]),
        ("grass_path_top", &["dirt_path_top"]),
        ("mycelium_top", &["mycelium_top"]),
        ("crafting_table_side", &["crafting_table_side"]),
        ("furnace_side", &["furnace_side"]),
        ("piston_top_normal", &["piston_top"]),
    ];
    if let Some((_, list)) = fixed.iter().find(|(k, _)| *k == n) {
        v.extend(list.iter().map(|s| s.to_string()));
    }
    if let Some(w) = n.strip_prefix("planks_") {
        v.push(format!("{}_planks", modern_wood(w)));
    }
    if let Some(w) = n.strip_prefix("log_") {
        match w.strip_suffix("_top") {
            Some(w) => v.push(format!("{}_log_top", modern_wood(w))),
            None => v.push(format!("{}_log", modern_wood(w))),
        }
    }
    if let Some(w) = n.strip_prefix("leaves_") {
        v.push(format!("{}_leaves", modern_wood(w)));
    }
    if let Some(w) = n.strip_prefix("sapling_") {
        v.push(format!("{}_sapling", modern_wood(w)));
    }
    if let Some(rest) = n.strip_prefix("door_") {
        if let Some((w, half)) = rest.rsplit_once('_') {
            let half = if half == "lower" { "bottom" } else { "top" };
            v.push(format!(
                "{}_door_{half}",
                if w == "wood" { "oak" } else { w }
            ));
        }
    }
    for c in COLORS {
        let m = modern_color(c);
        if n == format!("wool_colored_{c}") {
            v.push(format!("{m}_wool"));
        }
        if n == format!("hardened_clay_stained_{c}") {
            v.push(format!("{m}_terracotta"));
        }
        if n == format!("glass_{c}") {
            v.push(format!("{m}_stained_glass"));
        }
        if n == format!("glass_pane_top_{c}") {
            v.push(format!("{m}_stained_glass_pane_top"));
        }
    }
    v.push(n.to_string());
    v.dedup();
    v
}

/// (v495) Un monde Minecraft gardé en zip (tel qu'on le télécharge : `Carte/level.dat`,
/// `Carte/region/…`) : le dossier du monde dans l'archive (son préfixe, « Carte/ », ou vide
/// s'il est à la racine), là où sont `level.dat` et `region/`. `None` : pas un monde
/// Minecraft (ou une archive illisible).
pub fn minecraft_zip_root(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    let names: Vec<&str> = zip.file_names().collect();
    let mut roots: Vec<&str> = names
        .iter()
        .filter_map(|n| n.strip_suffix("level.dat"))
        .filter(|r| r.is_empty() || r.ends_with('/'))
        .filter(|r| names.iter().any(|n| n.starts_with(&format!("{r}region/"))))
        .collect();
    // Le plus haut dans l'archive (une sauvegarde rangée dans le monde ne compte pas).
    roots.sort_by_key(|r| r.matches('/').count());
    roots.first().map(|r| r.to_string())
}

/// (v495) Taille décompressée et nombre de fichiers au plus d'un monde Minecraft pris dans un
/// zip (une carte de CS fait quelques dizaines de mégaoctets).
pub const MINECRAFT_ZIP_MAX_BYTES: u64 = 4 << 30;
pub const MINECRAFT_ZIP_MAX_FILES: usize = 200_000;

/// (v495) Décompresse dans `dest` (qui ne doit pas exister) le monde Minecraft du dossier
/// `root` de l'archive `path` (`minecraft_zip_root`) : rien d'autre de l'archive. Un nom qui
/// sortirait de `dest` (« .. », chemin absolu, lecteur « C: », barre inverse) arrête tout ;
/// au-delà de `MINECRAFT_ZIP_MAX_BYTES` ou `MINECRAFT_ZIP_MAX_FILES`, aussi. Tout est écrit
/// d'abord dans un dossier à côté (`dest` suivi de « .decompression »), renommé en `dest` à la
/// fin : un monde à moitié décompressé n'apparaît jamais dans la liste.
pub fn extract_minecraft_zip(path: &Path, root: &str, dest: &Path) -> Result<()> {
    if dest.exists() {
        anyhow::bail!("{} existe déjà", dest.display());
    }
    let file = fs::File::open(path).with_context(|| format!("ouverture de {}", path.display()))?;
    let mut zip =
        zip::ZipArchive::new(std::io::BufReader::new(file)).context("archive zip invalide")?;
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".decompression");
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_dir_all(&tmp);
    let done = (|| -> Result<()> {
        fs::create_dir_all(&tmp)?;
        let (mut total, mut count) = (0u64, 0usize);
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            let name = f.name().to_owned();
            let Some(rel) = name.strip_prefix(root) else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let mut out = tmp.clone();
            for part in rel.split('/').filter(|p| !p.is_empty()) {
                let bad = part == ".."
                    || part == "."
                    || part.contains(['\\', ':'])
                    || part.chars().any(char::is_control);
                if bad {
                    anyhow::bail!("nom refusé dans l'archive : {name}");
                }
                out.push(part);
            }
            if f.is_dir() {
                fs::create_dir_all(&out)?;
                continue;
            }
            count += 1;
            if count > MINECRAFT_ZIP_MAX_FILES {
                anyhow::bail!("plus de {MINECRAFT_ZIP_MAX_FILES} fichiers dans l'archive");
            }
            if let Some(d) = out.parent() {
                fs::create_dir_all(d)?;
            }
            let mut w = fs::File::create(&out)?;
            // Compté pendant la lecture : la taille annoncée par l'archive ne suffit pas.
            let left = MINECRAFT_ZIP_MAX_BYTES - total;
            let n = std::io::copy(&mut (&mut f).take(left + 1), &mut w)?;
            total += n;
            if total > MINECRAFT_ZIP_MAX_BYTES {
                anyhow::bail!("plus de {} Go décompressés", MINECRAFT_ZIP_MAX_BYTES >> 30);
            }
        }
        if !tmp.join("level.dat").is_file() || !tmp.join("region").is_dir() {
            anyhow::bail!("pas de monde Minecraft dans « {root} »");
        }
        fs::rename(&tmp, dest)?;
        Ok(())
    })();
    if done.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    done
}

/// Décompresse les fichiers utiles d'un zip en mémoire. Si tout le contenu est dans un
/// dossier racine unique (`MonPack/textures/...`), ce préfixe est retiré.
fn read_zip(bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context("archive zip invalide")?;
    let names: Vec<String> = zip.file_names().map(str::to_owned).collect();
    // Racine du pack : celle de Minecraft (`…/assets/minecraft/`) en priorité — un pack peut
    // aussi contenir d'autres espaces de noms (fabric, forge…) — sinon le dossier qui
    // contient `textures/blocks` ou `textures/block`, sinon le premier `textures/`.
    let find = |pat: &str, keep: usize| {
        names
            .iter()
            .find_map(|n| n.find(pat).map(|i| n[..i + keep].to_owned()))
    };
    let prefix = find("assets/minecraft/textures/", "assets/minecraft/".len())
        .or_else(|| find("textures/blocks/", 0))
        .or_else(|| find("textures/block/", 0))
        .or_else(|| find("textures/", 0))
        .unwrap_or_default();
    let mut files = HashMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().to_owned();
        let Some(rel) = name.strip_prefix(&prefix) else {
            continue;
        };
        // Les sons et musiques ne sont pas encore utilisés : on ne garde que le reste.
        if rel.starts_with("sounds/") {
            continue;
        }
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf)?;
        files.insert(rel.to_owned(), buf);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v427) Entre les PC de la maison : par le réseau sans la ligne (et avec tout autre chose
    /// que `true`), en local avec `reseau_local=true` ; le choix se relit tel quel.
    #[test]
    fn le_choix_reseau_ou_local_se_relit() {
        let dir = std::env::temp_dir().join(format!("minelib-local-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("options.txt");
        assert!(!Options::load(&dir.join("absent.txt")).local_network);
        for (texte, voulu) in [
            ("reseau_local=true\n", true),
            ("reseau_local=false\n", false),
            ("reseau_local=oui\n", false),
            ("volume=1\n", false),
        ] {
            fs::write(&f, texte).unwrap();
            let o = Options::load(&f);
            assert_eq!(o.local_network, voulu, "{texte}");
            o.save(&f).unwrap();
            assert_eq!(Options::load(&f).local_network, voulu, "{texte}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// (v213) Le son des écrans : 50 % par défaut ; l'ancien défaut (100 %) y passe, un
    /// réglage choisi reste, et la nouvelle clé est relue telle quelle.
    /// (v298) `hote_direct` a trois valeurs (rien ou `auto`, `true`, `false`) et
    /// l'invitation d'un ami est gardée telle quelle quand les options sont réécrites.
    #[test]
    fn l_hote_direct_et_l_invitation_se_relisent() {
        let dir = std::env::temp_dir().join(format!("minelib-hote-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("options.txt");
        assert_eq!(Options::load(&dir.join("absent.txt")).host_direct, None);
        let invite = format!("{} {} Relais d'un ami", "ab".repeat(32), "cd".repeat(32));
        for (texte, voulu) in [
            ("hote_direct=true\n", Some(true)),
            ("hote_direct=false\n", Some(false)),
            ("hote_direct=auto\n", None),
            ("volume=1\n", None),
        ] {
            fs::write(&f, format!("{texte}invitation={invite}\n")).unwrap();
            let o = Options::load(&f);
            assert_eq!(o.host_direct, voulu, "{texte}");
            assert_eq!(o.invitation, invite);
            o.save(&f).unwrap();
            let again = Options::load(&f);
            assert_eq!((again.host_direct, again.invitation.as_str()), (voulu, invite.as_str()));
            // (v307) Le partage du journal réseau : pas encore demandé, puis oui ou non ;
            // la réception, non sans la ligne.
            assert_eq!((again.share_netlog, again.receive_netlogs), (None, false));
            assert_eq!(again.passeur, None);
            let mut o = again;
            o.share_netlog = Some(voulu != Some(false));
            o.receive_netlogs = true;
            o.save(&f).unwrap();
            let back = Options::load(&f);
            assert_eq!(back.share_netlog, Some(voulu != Some(false)));
            assert!(back.receive_netlogs);
            let mut o = back;
            o.passeur = Some(true);
            o.save(&f).unwrap();
            assert_eq!(Options::load(&f).passeur, Some(true));
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn le_son_des_ecrans_est_a_50_par_defaut() {
        let dir = std::env::temp_dir().join(format!("minelib-tele-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("options.txt");
        assert_eq!(Options::load(&dir.join("absent.txt")).volume_screens, 0.5);
        for (texte, voulu) in [
            ("volume_screens=1\n", 0.5),
            ("volume_screens=0.3\n", 0.3),
            ("volume_tele=1\n", 1.0),
            ("volume_tele=0.8\nvolume_screens=1\n", 0.8),
        ] {
            fs::write(&f, texte).unwrap();
            assert_eq!(Options::load(&f).volume_screens, voulu, "{texte}");
        }
        let mut o = Options::load(&f);
        o.volume_screens = 1.0;
        o.save(&f).unwrap();
        assert_eq!(Options::load(&f).volume_screens, 1.0);
        let _ = fs::remove_dir_all(&dir);
    }

    /// (v356) Le raytracing est désactivé par défaut, aussi pour qui l'avait de l'ancien
    /// défaut ; un choix fait depuis se garde.
    #[test]
    fn le_raytracing_est_desactive_par_defaut() {
        let dir = std::env::temp_dir().join(format!("minelib-rt-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("options.txt");
        assert!(!Options::load(&dir.join("absent.txt")).raytracing);
        fs::write(&f, "raytracing=true\n").unwrap();
        assert!(!Options::load(&f).raytracing);
        let mut o = Options::load(&f);
        o.raytracing = true;
        o.save(&f).unwrap();
        assert!(Options::load(&f).raytracing);
        let _ = fs::remove_dir_all(&dir);
    }

    /// (v445) Casque Bluetooth prioritaire : non par défaut ; le réglage se garde.
    #[test]
    fn le_casque_bluetooth_n_est_repris_que_si_on_le_demande() {
        let dir = std::env::temp_dir().join(format!("minelib-casque-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("options.txt");
        assert!(!Options::load(&dir.join("absent.txt")).bt_first);
        let mut o = Options::load(&f);
        o.bt_first = true;
        o.save(&f).unwrap();
        assert!(Options::load(&f).bt_first);
        assert!(fs::read_to_string(&f).unwrap().contains("casque_bt_prioritaire=true\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// (v355) Les bruitages se taisent en arrière-plan par défaut ; le réglage se garde.
    #[test]
    fn les_bruitages_se_taisent_en_arriere_plan_par_defaut() {
        let dir = std::env::temp_dir().join(format!("minelib-fond-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("options.txt");
        assert!(Options::load(&dir.join("absent.txt")).mute_background);
        fs::write(&f, "volume=0.5\n").unwrap();
        assert!(Options::load(&f).mute_background);
        let mut o = Options::load(&f);
        o.mute_background = false;
        o.save(&f).unwrap();
        assert!(!Options::load(&f).mute_background);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_pack_has_textures() {
        let p = ResourcePack::builtin().unwrap();
        let stone = p.image("textures/blocks/stone.png").unwrap();
        assert_eq!((stone.width, stone.height), (16, 16));
        assert!(p.image("textures/gui/button.png").is_some());
        assert!(p.read("CREDITS.txt").is_some());
    }

    #[test]
    fn partial_pack_falls_back_to_default() {
        let dir = std::env::temp_dir().join(format!("minelib-pack-{}", std::process::id()));
        fs::create_dir_all(dir.join("textures/blocks")).unwrap();
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]));
        img.save(dir.join("textures/blocks/stone.png")).unwrap();
        let p = ResourcePack::open(&PackInfo {
            name: "rouge".into(),
            path: dir.clone(),
        })
        .unwrap();
        assert_eq!(
            p.image("textures/blocks/stone.png").unwrap().pixel(0, 0),
            [255, 0, 0, 255]
        );
        assert!(
            p.image("textures/blocks/dirt.png").is_some(),
            "repli sur le pack par défaut"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_gray_pixels_are_tinted() {
        // Feuille grise avec un fruit jaune : le gris devient vert, le jaune reste jaune.
        let mut img = Rgba {
            width: 2,
            height: 1,
            data: vec![120, 120, 120, 255, 230, 200, 40, 255],
        };
        tint_gray(&mut img, FOLIAGE_TINT);
        assert!(
            img.data[1] > img.data[0] && img.data[1] > img.data[2],
            "gris teinté en vert"
        );
        assert_eq!(&img.data[4..8], &[230, 200, 40, 255], "jaune inchangé");
    }

    #[test]
    fn minecraft_style_pack_is_found_and_tinted() {
        use std::io::Write;
        // Zip façon pack Minecraft moderne, avec un autre espace de noms en premier.
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let opt = zip::write::SimpleFileOptions::default();
            let png = |c: [u8; 4]| {
                let mut out = Vec::new();
                image::RgbaImage::from_pixel(32, 32, image::Rgba(c))
                    .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                    .unwrap();
                out
            };
            z.start_file("assets/fabric/textures/gui/x.png", opt)
                .unwrap();
            z.write_all(&png([1, 2, 3, 255])).unwrap();
            z.start_file("assets/minecraft/textures/block/oak_planks.png", opt)
                .unwrap();
            z.write_all(&png([200, 100, 50, 255])).unwrap();
            z.start_file("assets/minecraft/textures/block/grass_block_top.png", opt)
                .unwrap();
            z.write_all(&png([200, 200, 200, 255])).unwrap();
            z.finish().unwrap();
        }
        let dir = std::env::temp_dir().join(format!("minelib-mcpack-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Faithful.zip");
        fs::write(&path, buf.into_inner()).unwrap();
        let p = ResourcePack::open(&PackInfo {
            name: "Faithful".into(),
            path,
        })
        .unwrap();
        let planks = p.block_image("planks_oak").unwrap();
        assert_eq!(
            (planks.width, planks.pixel(0, 0)),
            (32, [200, 100, 50, 255])
        );
        let grass = p.block_image("grass_top").unwrap();
        assert!(
            grass.pixel(0, 0)[1] > grass.pixel(0, 0)[0] + 20,
            "herbe teintée en vert : {:?}",
            grass.pixel(0, 0)
        );
        // Absent du pack : pack par défaut.
        assert_eq!(p.block_image("stone").unwrap().width, 16);
        assert_eq!(
            p.own_block_textures(&["planks_oak", "grass_top", "stone"]),
            2
        );
        assert_eq!(modern_names("leaves_big_oak_opaque")[0], "dark_oak_leaves");
        assert_eq!(modern_names("door_spruce_lower")[0], "spruce_door_bottom");
        assert_eq!(modern_names("wool_colored_silver")[0], "light_gray_wool");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn init_creates_layout_and_installs_default_pack() {
        let dir = std::env::temp_dir().join(format!("minelib-test-{}", std::process::id()));
        std::env::set_var("MINELIB_HOME", &dir);
        let paths = init().unwrap();
        assert!(paths.saves.is_dir());
        let packs = list_packs(&paths.resourcepacks);
        assert_eq!(packs.len(), 1);
        assert_eq!(packs[0].name, DEFAULT_PACK);
        let pack = ResourcePack::open(&packs[0]).unwrap();
        assert!(pack.block_image("grass_top").is_some());
        let mut o = Options::load(&paths.options);
        // (v201) Torches en lumières ponctuelles : non par défaut, gardé ensuite. (v228)
        // Pareil pour la partie graphique intégrée.
        assert!(!o.point_torches && !o.igpu && !o.invisible);
        // (v443) Rayons de lumière : oui par défaut, gardé ensuite.
        assert!(o.light_rays);
        o.light_rays = false;
        // (v443) Image sans déchirure : oui par défaut, gardé ensuite.
        assert!(o.tear_free);
        o.tear_free = false;
        // (v448) Échelle de rendu de la partie graphique intégrée : 50 % par défaut, gardée.
        assert_eq!(o.render_scale_igpu, IGPU_SCALE);
        o.render_scale_igpu = 0.75;
        // (v472) Le profil NVIDIA du jeu : jamais fait au départ, gardé ensuite.
        assert_eq!(o.nvidia_profile, "");
        o.nvidia_profile = "refuse".into();
        // (v234) Volume de la météo : 100 % par défaut, gardé ensuite.
        assert_eq!(o.volume_weather, 1.0);
        o.resource_pack = "Autre".into();
        o.point_torches = true;
        o.igpu = true;
        o.invisible = true;
        o.volume_weather = 0.35;
        o.save(&paths.options).unwrap();
        let back = Options::load(&paths.options);
        assert_eq!(back.resource_pack, "Autre");
        assert!(back.point_torches && back.igpu && back.invisible);
        assert!(!back.light_rays);
        assert!(!back.tear_free);
        assert_eq!(back.render_scale_igpu, 0.75);
        assert_eq!(back.nvidia_profile, "refuse");
        assert_eq!(back.volume_weather, 0.35);
        // (v499) La façon de jouer et la manette : « auto » par défaut, gardées ensuite.
        assert_eq!(back.play_style, PlayStyle::Auto);
        assert_eq!(
            (back.pad_sensitivity, back.pad_invert_y, back.fps_keys_seen),
            (1.0, false, false)
        );
        // (v513) La vue au doigt : (v526) x1 de base, (v528) puis 110 %.
        assert_eq!(back.touch_look_speed, TOUCH_LOOK_DEFAULT);
        assert!((TOUCH_LOOK_DEFAULT - 1.1).abs() < 1e-6);
        // (v517) L'aide à la visée : oui de base. (v518) Boutons tactiles à leur taille, droitier.
        assert!(back.aim_assist);
        assert_eq!((back.touch_button_size, back.touch_left_handed), (1.0, false));
        let mut o = back.clone();
        o.aim_assist = false;
        o.touch_button_size = 1.25;
        o.touch_left_handed = true;
        o.play_style = PlayStyle::Pad;
        o.pad_sensitivity = 1.6;
        o.pad_invert_y = true;
        o.fps_keys_seen = true;
        o.touch_look_speed = 2.5;
        o.save(&paths.options).unwrap();
        let back = Options::load(&paths.options);
        assert_eq!(back.play_style, PlayStyle::Pad);
        assert_eq!(
            (back.pad_sensitivity, back.pad_invert_y, back.fps_keys_seen),
            (1.6, true, true)
        );
        assert_eq!(back.touch_look_speed, 2.5);
        // (v526) « 2 fois trop forte » : un réglage gardé sous l'ancien nom (2 de base) est repris
        // à moitié ; (v528) « à 110 % » : celui de la v526 (`vitesse_vue_tactile`) 10 % plus
        // rapide ; le nom le plus récent passe devant ; tout reste dans ses bornes.
        for (texte, attendu) in [
            ("vitesse_vue_doigt=2\n", 1.1),
            ("vitesse_vue_doigt=3.5\n", 1.925),
            ("vitesse_vue_doigt=0.5\n", TOUCH_LOOK_MIN),
            ("vitesse_vue_tactile=1\n", 1.1),
            ("vitesse_vue_doigt=4\nvitesse_vue_tactile=1.4\n", 1.54),
            ("vitesse_vue_tactile=1.4\nvitesse_vue_au_doigt=0.8\n", 0.8),
            ("vitesse_vue_tactile=9\n", TOUCH_LOOK_MAX),
            ("vitesse_vue_au_doigt=9\n", TOUCH_LOOK_MAX),
        ] {
            std::fs::write(&paths.options, texte).unwrap();
            let lu = Options::load(&paths.options).touch_look_speed;
            assert!((lu - attendu).abs() < 1e-6, "{texte:?} : {lu}");
        }
        assert!(!back.aim_assist);
        assert_eq!((back.touch_button_size, back.touch_left_handed), (1.25, true));
        // (v520) Les boutons de la manette changés de place, gardés ; une place abîmée (un
        // bouton deux fois) est oubliée.
        let mut o = back.clone();
        o.pad_map_fps.swap(0, 1);
        o.save(&paths.options).unwrap();
        let back = Options::load(&paths.options);
        assert_eq!(back.pad_map_fps[..2], [1, 0]);
        assert_eq!(back.pad_map_build, PAD_MAP_BASE);
        assert_eq!(pad_map_lue("0,0,2,3,4,5,6,7,8,9,10,11,12,13,14,15"), None);
        assert_eq!(pad_map_lue("1,2"), None);
        for p in PlayStyle::ALL {
            assert_eq!(PlayStyle::from_key(p.key()), p);
        }
        assert_eq!(PlayStyle::from_key("autre"), PlayStyle::Auto);
        // Une valeur inconnue : comme jamais fait.
        let text = fs::read_to_string(&paths.options).unwrap();
        fs::write(
            &paths.options,
            text.replace("profil_nvidia=refuse", "profil_nvidia=oui"),
        )
        .unwrap();
        assert_eq!(Options::load(&paths.options).nvidia_profile, "");
        let _ = fs::remove_dir_all(dir);
    }

    /// (v495) Un monde Minecraft en zip : décompressé seulement s'il est sain. Le dossier du
    /// monde est trouvé dans l'archive (`Carte/`), un nom qui sort du dossier (« .. ») refuse
    /// tout, sans rien laisser.
    #[test]
    fn a_minecraft_zip_is_unpacked_only_when_safe() {
        use std::io::Write;
        let zip_of = |files: &[(&str, &[u8])]| {
            let mut buf = std::io::Cursor::new(Vec::new());
            {
                let mut z = zip::ZipWriter::new(&mut buf);
                let opt = zip::write::SimpleFileOptions::default();
                for (name, data) in files {
                    if name.ends_with('/') {
                        z.add_directory(name.trim_end_matches('/'), opt).unwrap();
                    } else {
                        z.start_file(*name, opt).unwrap();
                        z.write_all(data).unwrap();
                    }
                }
                z.finish().unwrap();
            }
            buf.into_inner()
        };
        let dir = std::env::temp_dir().join(format!("minelib-mczip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // Un monde rangé dans un dossier, avec une copie de secours plus bas (pas elle).
        let good = dir.join("Dust II.zip");
        fs::write(
            &good,
            zip_of(&[
                ("Dust II 1.12.2/", b""),
                ("Dust II 1.12.2/level.dat", b"nbt"),
                ("Dust II 1.12.2/region/r.0.0.mca", b"chunks"),
                ("Dust II 1.12.2/data/villages.dat", b"v"),
                ("Dust II 1.12.2/backup/level.dat", b"old"),
                ("Dust II 1.12.2/backup/region/r.0.0.mca", b"old"),
                ("Lisez-moi.txt", b"hors du monde"),
            ]),
        )
        .unwrap();
        let root = minecraft_zip_root(&good).unwrap();
        assert_eq!(root, "Dust II 1.12.2/");
        let dest = dir.join("Dust II");
        extract_minecraft_zip(&good, &root, &dest).unwrap();
        assert_eq!(fs::read(dest.join("level.dat")).unwrap(), b"nbt");
        assert_eq!(fs::read(dest.join("region/r.0.0.mca")).unwrap(), b"chunks");
        assert!(dest.join("data/villages.dat").is_file());
        assert!(
            !dest.join("Lisez-moi.txt").exists(),
            "rien d'autre de l'archive"
        );
        assert!(
            extract_minecraft_zip(&good, &root, &dest).is_err(),
            "déjà là"
        );
        // Un nom qui sort du dossier : refusé, rien ne reste (ni le monde, ni le fichier).
        let evil = dir.join("Piege.zip");
        fs::write(
            &evil,
            zip_of(&[
                ("Piege/level.dat", b"nbt"),
                ("Piege/region/r.0.0.mca", b"chunks"),
                ("Piege/../../evil.txt", b"x"),
            ]),
        )
        .unwrap();
        let root = minecraft_zip_root(&evil).unwrap();
        let dest = dir.join("Piege");
        assert!(extract_minecraft_zip(&evil, &root, &dest).is_err());
        assert!(!dest.exists() && !dir.join("Piege.decompression").exists());
        assert!(!dir.join("evil.txt").exists() && !dir.parent().unwrap().join("evil.txt").exists());
        // Une archive sans monde Minecraft (un pack de textures) : pas un monde.
        let pack = dir.join("Pack.zip");
        fs::write(
            &pack,
            zip_of(&[("assets/minecraft/textures/block/a.png", b"x")]),
        )
        .unwrap();
        assert!(minecraft_zip_root(&pack).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
