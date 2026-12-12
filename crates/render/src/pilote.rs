//! (v443) Les réglages du pilote NVIDIA qui décident de l'affichage des images, lus (jamais
//! écrits) au lancement et dits au journal : synchronisation verticale, limite d'images, G-SYNC,
//! images préparées d'avance.
//!
//! « PC fixe : voir pourquoi le jeu ne dépasse pas 144 FPS, vitesse de mon écran » (Viendax,
//! 5 décembre) : là-bas le jeu demande un affichage sans attente (`Immediate`), prépare une image
//! en 2,5 ms, la carte la dessine en 1,5 ms, et c'est l'envoi de l'image à l'écran qui attend 4 à
//! 5 ms par image, pile ce qu'il faut pour tomber à 144. Le pilote applique ses réglages par-dessus
//! la demande du jeu : sans les lire, le journal ne peut pas dire lequel retient les images.
//!
//! Lecture seule, par NVAPI (`nvapi64.dll`, déjà chargée pour Reflex par `latency.rs`), sur un fil
//! à part (le pilote relit sa base de profils). Les numéros et les structures sont ceux des
//! en-têtes publics de NVIDIA (`nvapi_interface.h`, `nvapi.h`, `NvApiDriverSettings.h`). Rien
//! sans pilote NVIDIA.
//!
//! (v472) « Profil NVIDIA pour le PC fixe » (Viendax, 7 décembre) : là-bas, les réglages
//! généraux du pilote limitent tous les programmes à 144 images par seconde, et le jeu n'a pas de
//! profil à lui. Le jeu peut écrire le sien (`write_profile` : « Minelib », pour `minelib.exe`,
//! sans limite d'images, la synchronisation au choix du jeu), sans rien changer pour les autres
//! programmes ; `crate::pilote::Reading::limited` dit quand. Qui décide et qui demande les droits
//! d'administrateur : le jeu (`nvidia.rs`).

// (Hors de Windows, seul l'essai se sert de la mise en phrase.)
#![cfg_attr(not(windows), allow(dead_code))]

/// (v472) Ce que le pilote dit pour ce programme, lu au lancement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// Les réglages lus viennent du profil de ce programme (sinon : des réglages généraux).
    pub own: bool,
    /// Chaque réglage qui a répondu : (numéro, valeur, origine).
    pub read: Vec<(u32, u32, u32)>,
    /// La ligne du journal.
    pub line: String,
}

impl Reading {
    /// (v472) Les réglages généraux brident les images de ce programme, qui n'a pas de profil à
    /// lui : une limite d'images du pilote, ou une synchronisation verticale forcée. Ce que règle
    /// le profil d'un programme est le choix de son joueur : jamais compté.
    pub fn limited(&self) -> bool {
        !self.own
            && self.read.iter().any(|&(id, value, _)| {
                (id == FRAME_LIMIT && value > 0) || (id == VSYNC && VSYNC_FORCED.contains(&value))
            })
    }

    /// (v496) « Encore des déchirures entre le haut et le bas de l'écran, quand il n'y avait pas
    /// le profil NVIDIA en tout cas » (Viendax, 12 décembre, ses journaux du PC fixe des 4 au
    /// 6 décembre). Les réglages généraux coupent de force la synchronisation verticale, et ce
    /// programme n'a pas de profil à lui : le pilote montre chaque image tout de suite, même au
    /// milieu d'un rafraîchissement, quel que soit le mode d'affichage demandé — le réglage
    /// « Image sans déchirure » du jeu n'y peut rien. Sur son PC fixe, c'est le profil écrit
    /// pour la limite d'images (v472) qui les a fait cesser ; sans limite d'images, rien ne
    /// l'aurait écrit.
    pub fn tears(&self) -> bool {
        !self.own
            && self
                .read
                .iter()
                .any(|&(id, value, _)| id == VSYNC && value == VSYNC_OFF)
    }
}

/// Une ligne pour le journal ; `None` : pas de pilote NVIDIA (ou pas sous Windows).
pub fn report() -> Option<String> {
    read().map(|r| r.line)
}

/// (v472) Les réglages du pilote pour ce programme ; `None` : pas de pilote NVIDIA (ou pas sous
/// Windows).
pub fn read() -> Option<Reading> {
    #[cfg(windows)]
    {
        win::read_settings()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// (v472) La lecture faite au lancement (par le fil des réglages du pilote du rendu), gardée
/// pour le jeu : `keep` une fois, `last` ensuite.
static LAST: std::sync::OnceLock<Reading> = std::sync::OnceLock::new();

/// Garde la lecture du lancement (la première seulement).
pub fn keep(r: Reading) {
    let _ = LAST.set(r);
}

/// La lecture du lancement, une fois faite (jamais sans pilote NVIDIA).
pub fn last() -> Option<&'static Reading> {
    LAST.get()
}

/// (v472) Le profil que le jeu écrit pour lui-même : son nom, le programme qu'il couvre (le
/// nom seul : quel que soit son dossier), et ses réglages : pas de limite d'images, la
/// synchronisation verticale au choix du jeu (« Image sans déchirure », v443).
pub const PROFILE: &str = "Minelib";
pub const EXE: &str = "minelib.exe";
pub const PROFILE_SETTINGS: [(u32, u32); 2] = [(FRAME_LIMIT, 0), (VSYNC, VSYNC_GAME)];

/// (v472) Pourquoi le profil n'a pas été écrit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteError {
    /// Pas de pilote NVIDIA (ou pas sous Windows).
    NoDriver,
    /// Une étape refusée par le pilote : laquelle, et le code de NVAPI.
    Refused(&'static str, i32),
}

/// Étape de l'enregistrement des réglages dans la base du pilote (`WriteError::Refused`).
pub const SAVE_STEP: &str = "enregistrement";

impl WriteError {
    /// Refusé faute de droits : `NVAPI_INVALID_USER_PRIVILEGE` (−137), `NVAPI_ACCESS_DENIED`
    /// (−175), ou l'enregistrement refusé sans plus de précision (−1, ce que rendent des pilotes
    /// à un compte sans droits d'administrateur). Les droits d'administrateur peuvent y faire
    /// quelque chose ; pas à une autre erreur.
    pub fn needs_admin(self) -> bool {
        matches!(self, WriteError::Refused(_, -137 | -175))
            || self == WriteError::Refused(SAVE_STEP, -1)
    }
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::NoDriver => write!(f, "pas de pilote NVIDIA"),
            WriteError::Refused(step, code) => {
                write!(f, "{step} refusé par le pilote (NVAPI {code})")
            }
        }
    }
}

/// (v472) Écrit le profil du jeu (`PROFILE`, pour `EXE`, réglages `PROFILE_SETTINGS`) dans la
/// base du pilote : `Ok(true)`. Un programme qui a déjà un profil (fait par son joueur dans le
/// panneau de NVIDIA, ou par une version d'avant) le garde tel quel : `Ok(false)`, rien
/// d'écrit. `nvapi64.dll` n'est pris que dans le dossier système de Windows (le jeu peut tourner
/// élevé pour ça : rien ne se charge à sa place depuis le dossier du jeu).
pub fn write_profile() -> Result<bool, WriteError> {
    #[cfg(windows)]
    {
        win::write_profile()
    }
    #[cfg(not(windows))]
    {
        Err(WriteError::NoDriver)
    }
}

/// `text` dans un `NvAPI_UnicodeString` (2 048 caractères de 16 bits, le dernier zéro ;
/// coupé au-delà).
fn unicode(text: &str, out: &mut [u16]) {
    out.fill(0);
    let room = out.len().saturating_sub(1);
    for (slot, c) in out[..room].iter_mut().zip(text.encode_utf16()) {
        *slot = c;
    }
}

/// Ce que vaut un réglage, en clair (`raw` : sa valeur dans le profil).
fn tell(id: u32, raw: u32) -> String {
    match (id, raw) {
        (VSYNC, VSYNC_GAME) => "au choix du jeu".into(),
        (VSYNC, VSYNC_OFF) => "coupée de force".into(),
        (VSYNC, 0x4781_4940) => "FORCÉE (une image par rafraîchissement de l'écran)".into(),
        (VSYNC, 0x3261_0244) => "FORCÉE, une image tous les 2 rafraîchissements".into(),
        (VSYNC, 0x7127_1021) => "FORCÉE, une image tous les 3 rafraîchissements".into(),
        (VSYNC, 0x1324_5256) => "FORCÉE, une image tous les 4 rafraîchissements".into(),
        (VSYNC, 0x1888_8888) => "rapide (sans déchirure ni plafond)".into(),
        (TEAR, 0x9686_1077) => "non".into(),
        (TEAR, 0x9994_1284) => "oui".into(),
        (FRAME_LIMIT, 0) => "aucune".into(),
        (FRAME_LIMIT, n) => format!("{n} IMAGES PAR SECONDE"),
        (PRERENDER, 0) => "au choix du jeu".into(),
        (PRERENDER, n) => format!("{n}"),
        (VRR_MODE, 0) => "coupé".into(),
        (VRR_MODE, 1) => "en plein écran seulement".into(),
        (VRR_MODE, 2) => "en plein écran et en fenêtre".into(),
        (VRR_APP, 0) => "permis".into(),
        (VRR_APP, 1) => "coupé de force".into(),
        (VRR_APP, 2) => "refusé".into(),
        (VRR_APP, 3) => "ULMB".into(),
        (VRR_APP, 4) => "fréquence fixe".into(),
        (LOW_LATENCY, 0) => "coupée".into(),
        (LOW_LATENCY, 1) => "activée".into(),
        (LOW_LATENCY, 2) => "ultra".into(),
        (_, n) => format!("{n:#x}"),
    }
}

/// D'où vient la valeur lue (`NVDRS_SETTING_LOCATION`). (v448) 0 : le profil lu lui-même, qui
/// est celui du programme (`own`) ou, sans profil pour lui, les réglages généraux (le journal
/// du 5 décembre disait « profil du programme » pour des réglages généraux).
fn from(location: u32, own: bool) -> &'static str {
    match location {
        0 if own => "profil du programme",
        0 => "réglages généraux",
        1 => "profil général",
        2 => "réglages généraux",
        _ => "valeur d'usine",
    }
}

// Numéros des réglages (`NvApiDriverSettings.h` ; la latence faible n'y est pas : numéro connu
// des outils de profils, lu tel quel).
const VSYNC: u32 = 0x00a8_79cf;
/// (v472) La synchronisation verticale au choix du jeu (`VSYNCMODE_PASSIVE`), et forcée (une
/// image tous les 1 à 4 rafraîchissements de l'écran).
const VSYNC_GAME: u32 = 0x6092_5292;
/// (v496) Coupée de force (`VSYNCMODE_FORCEOFF`) : des images coupées en deux, même quand le
/// programme demande des images entières (`Reading::tears`).
const VSYNC_OFF: u32 = 0x0841_6747;
const VSYNC_FORCED: [u32; 4] = [0x4781_4940, 0x3261_0244, 0x7127_1021, 0x1324_5256];
const TEAR: u32 = 0x005a_375c;
const FRAME_LIMIT: u32 = 0x1083_5002;
const PRERENDER: u32 = 0x007b_a09e;
const VRR_MODE: u32 = 0x1194_f158;
const VRR_APP: u32 = 0x10a8_79cf;
const LOW_LATENCY: u32 = 0x0005_f543;

/// Les réglages lus, dans l'ordre du journal, avec leur nom.
const SETTINGS: [(u32, &str); 7] = [
    (VSYNC, "synchronisation verticale"),
    (TEAR, "synchronisation adaptative"),
    (FRAME_LIMIT, "limite d'images du pilote"),
    (VRR_MODE, "G-SYNC"),
    (VRR_APP, "G-SYNC pour ce programme"),
    (PRERENDER, "images préparées d'avance"),
    (LOW_LATENCY, "latence faible"),
];

/// La ligne du journal : le profil lu, puis chaque réglage qui a répondu (valeur, origine).
fn line(profile: &str, own: bool, read: &[(u32, u32, u32)]) -> String {
    let mut out = format!("pilote NVIDIA (réglages lus dans « {profile} ») :");
    if read.is_empty() {
        out.push_str(" aucun réglage lisible");
        return out;
    }
    for (k, (id, raw, location)) in read.iter().enumerate() {
        let name = SETTINGS.iter().find(|s| s.0 == *id).map_or("?", |s| s.1);
        out.push_str(if k == 0 { " " } else { " ; " });
        out.push_str(&format!(
            "{name} : {} ({})",
            tell(*id, *raw),
            from(*location, own)
        ));
    }
    out
}

#[cfg(windows)]
mod win {
    use super::{
        line, unicode, Reading, WriteError, EXE, PROFILE, PROFILE_SETTINGS, SAVE_STEP, SETTINGS,
    };
    use std::ffi::{c_char, c_void};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    /// `LOAD_LIBRARY_SEARCH_SYSTEM32` : seulement le dossier système de Windows.
    const SEARCH_SYSTEM32: u32 = 0x0000_0800;

    type QueryInterface = unsafe extern "C" fn(u32) -> *mut c_void;
    type Init = unsafe extern "C" fn() -> i32;
    type CreateSession = unsafe extern "C" fn(*mut *mut c_void) -> i32;
    type OnSession = unsafe extern "C" fn(*mut c_void) -> i32;
    type GetProfile = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> i32;
    type FindApp =
        unsafe extern "C" fn(*mut c_void, *const u16, *mut *mut c_void, *mut Application) -> i32;
    type GetSetting = unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut Setting) -> i32;
    type GetProfileInfo = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Profile) -> i32;
    type FindProfile = unsafe extern "C" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32;
    type CreateProfile = unsafe extern "C" fn(*mut c_void, *mut Profile, *mut *mut c_void) -> i32;
    type CreateApp = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Application) -> i32;
    type SetSetting = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Setting) -> i32;

    // `nvapi_interface.h`.
    const ID_INITIALIZE: u32 = 0x0150_e828;
    const ID_CREATE_SESSION: u32 = 0x0694_d52e;
    const ID_DESTROY_SESSION: u32 = 0xdad9_cff8;
    const ID_LOAD_SETTINGS: u32 = 0x375d_bd6b;
    const ID_GET_BASE_PROFILE: u32 = 0xda84_66a0;
    const ID_FIND_APPLICATION: u32 = 0xeee5_66b2;
    const ID_GET_SETTING: u32 = 0x73bf_8338;
    const ID_GET_PROFILE_INFO: u32 = 0x61cd_6fd6;
    // (v472) Pour écrire le profil du jeu.
    const ID_FIND_PROFILE: u32 = 0x7e4a_9a0b;
    const ID_CREATE_PROFILE: u32 = 0xcc17_6068;
    const ID_CREATE_APPLICATION: u32 = 0x4347_a9de;
    const ID_SET_SETTING: u32 = 0x577d_d202;
    const ID_SAVE_SETTINGS: u32 = 0xfcbc_7e14;
    /// `NVAPI_INCOMPATIBLE_STRUCT_VERSION` : un pilote plus ancien que la structure.
    const INCOMPATIBLE_STRUCT: i32 = -9;

    /// `NvAPI_UnicodeString` : 2 048 caractères de 16 bits.
    const TEXT: usize = 2048;

    /// `NVDRS_SETTING_V1` (`#pragma pack(4)`) : la valeur est dans une union de 4 100 octets
    /// (un nombre de 32 bits au début pour les réglages lus ici).
    #[repr(C)]
    struct Setting {
        version: u32,
        name: [u16; TEXT],
        id: u32,
        kind: u32,
        location: u32,
        is_current_predefined: u32,
        is_predefined_valid: u32,
        predefined: [u8; 4100],
        current: [u8; 4100],
    }

    /// `NVDRS_APPLICATION_V4`.
    #[repr(C)]
    struct Application {
        version: u32,
        is_predefined: u32,
        app_name: [u16; TEXT],
        friendly_name: [u16; TEXT],
        launcher: [u16; TEXT],
        file_in_folder: [u16; TEXT],
        flags: u32,
        command_line: [u16; TEXT],
    }

    /// `NVDRS_PROFILE_V1`.
    #[repr(C)]
    struct Profile {
        version: u32,
        name: [u16; TEXT],
        gpu_support: u32,
        is_predefined: u32,
        apps: u32,
        settings: u32,
    }

    // Les tailles des en-têtes de NVIDIA (le pilote refuse une structure d'une autre taille : la
    // version la porte).
    const _: () = assert!(std::mem::size_of::<Setting>() == 12320);
    const _: () = assert!(std::mem::size_of::<Application>() == 20492);
    const _: () = assert!(std::mem::size_of::<Profile>() == 4116);

    /// MAKE_NVAPI_VERSION : taille de la structure | (version << 16).
    fn version<T>(v: u32) -> u32 {
        std::mem::size_of::<T>() as u32 | (v << 16)
    }

    /// Une structure du pilote, toute à zéro, hors de la pile (jusqu'à 20 Ko).
    fn zeroed<T>() -> Box<T> {
        // SAFETY : seulement des entiers et des tableaux d'entiers (voir plus haut) : tout à
        // zéro est une valeur permise.
        unsafe { Box::<T>::new_zeroed().assume_init() }
    }

    fn text(t: &[u16]) -> String {
        let end = t.iter().position(|c| *c == 0).unwrap_or(t.len());
        String::from_utf16_lossy(&t[..end])
    }

    pub fn read_settings() -> Option<Reading> {
        // SAFETY : fonctions de NVAPI appelées avec les structures de ses en-têtes, à leur
        // taille, que le pilote remplit ; la session est rendue avant de sortir.
        unsafe {
            let module = LoadLibraryA(c"nvapi64.dll".as_ptr());
            if module.is_null() {
                return None;
            }
            let qi = GetProcAddress(module, c"nvapi_QueryInterface".as_ptr());
            if qi.is_null() {
                return None;
            }
            let qi = std::mem::transmute::<*mut c_void, QueryInterface>(qi);
            let get = |id: u32| {
                let f = qi(id);
                (!f.is_null()).then_some(f)
            };
            let init = std::mem::transmute::<*mut c_void, Init>(get(ID_INITIALIZE)?);
            if init() != 0 {
                return None;
            }
            let create = std::mem::transmute::<*mut c_void, CreateSession>(get(ID_CREATE_SESSION)?);
            let destroy = std::mem::transmute::<*mut c_void, OnSession>(get(ID_DESTROY_SESSION)?);
            let load = std::mem::transmute::<*mut c_void, OnSession>(get(ID_LOAD_SETTINGS)?);
            let base = std::mem::transmute::<*mut c_void, GetProfile>(get(ID_GET_BASE_PROFILE)?);
            let find = std::mem::transmute::<*mut c_void, FindApp>(get(ID_FIND_APPLICATION)?);
            let setting = std::mem::transmute::<*mut c_void, GetSetting>(get(ID_GET_SETTING)?);
            let info =
                std::mem::transmute::<*mut c_void, GetProfileInfo>(get(ID_GET_PROFILE_INFO)?);
            let mut session = std::ptr::null_mut();
            if create(&mut session) != 0 || session.is_null() {
                return None;
            }
            let out = read(session, load, base, find, setting, info);
            destroy(session);
            Some(out)
        }
    }

    /// Une lecture sans réglage (la raison dans la ligne du journal).
    fn unread(line: String) -> Reading {
        Reading {
            line,
            ..Reading::default()
        }
    }

    /// # Safety
    /// `session` : une session ouverte ; les fonctions : celles de NVAPI.
    unsafe fn read(
        session: *mut c_void,
        load: OnSession,
        base: GetProfile,
        find: FindApp,
        setting: GetSetting,
        info: GetProfileInfo,
    ) -> Reading {
        let st = load(session);
        if st != 0 {
            return unread(format!("pilote NVIDIA : réglages illisibles (erreur {st})"));
        }
        // Le profil de ce programme s'il en a un (réglages « par programme » du panneau de
        // configuration), sinon les réglages généraux.
        let mut profile = std::ptr::null_mut();
        let exe: Vec<u16> = std::env::current_exe()
            .map(|p| p.as_os_str().encode_wide().collect())
            .unwrap_or_default();
        let mut own = false;
        if !exe.is_empty() && exe.len() < TEXT {
            let mut name = Box::new([0u16; TEXT]);
            name[..exe.len()].copy_from_slice(&exe);
            let mut app = zeroed::<Application>();
            app.version = version::<Application>(4);
            own = find(session, name.as_ptr(), &mut profile, &mut *app) == 0 && !profile.is_null();
        }
        if !own {
            profile = std::ptr::null_mut();
            let st = base(session, &mut profile);
            if st != 0 || profile.is_null() {
                return unread(format!("pilote NVIDIA : profil illisible (erreur {st})"));
            }
        }
        let mut p = zeroed::<Profile>();
        p.version = version::<Profile>(1);
        let name = if info(session, profile, &mut *p) == 0 {
            text(&p.name)
        } else {
            String::new()
        };
        let name = match (own, name.is_empty()) {
            (true, false) => format!("{name}, le profil de ce programme"),
            (true, true) => "le profil de ce programme".into(),
            (false, false) => format!("{name}, les réglages généraux"),
            (false, true) => "les réglages généraux".into(),
        };
        let mut found = Vec::new();
        for (id, _) in SETTINGS {
            let mut s = zeroed::<Setting>();
            s.version = version::<Setting>(1);
            // Un réglage que ce pilote ne connaît pas : passé (erreur « réglage introuvable »).
            if setting(session, profile, id, &mut *s) == 0 && s.kind == 0 {
                let raw =
                    u32::from_le_bytes([s.current[0], s.current[1], s.current[2], s.current[3]]);
                found.push((id, raw, s.location));
            }
        }
        Reading {
            own,
            line: line(&name, own, &found),
            read: found,
        }
    }

    /// (v472) Voir `super::write_profile`.
    pub fn write_profile() -> Result<bool, WriteError> {
        let dll: Vec<u16> = "nvapi64.dll".encode_utf16().chain([0]).collect();
        // SAFETY : comme `read_settings` ; les structures écrites sont celles des en-têtes, à
        // leur taille, remplies ici ; la session est rendue avant de sortir.
        unsafe {
            let module = LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), SEARCH_SYSTEM32);
            if module.is_null() {
                return Err(WriteError::NoDriver);
            }
            let qi = GetProcAddress(module, c"nvapi_QueryInterface".as_ptr());
            if qi.is_null() {
                return Err(WriteError::NoDriver);
            }
            let qi = std::mem::transmute::<*mut c_void, QueryInterface>(qi);
            let get = |id: u32| {
                let f = qi(id);
                (!f.is_null()).then_some(f).ok_or(WriteError::NoDriver)
            };
            let init = std::mem::transmute::<*mut c_void, Init>(get(ID_INITIALIZE)?);
            if init() != 0 {
                return Err(WriteError::NoDriver);
            }
            let f = Writer {
                load: std::mem::transmute::<*mut c_void, OnSession>(get(ID_LOAD_SETTINGS)?),
                find_app: std::mem::transmute::<*mut c_void, FindApp>(get(ID_FIND_APPLICATION)?),
                find_profile: std::mem::transmute::<*mut c_void, FindProfile>(get(
                    ID_FIND_PROFILE,
                )?),
                create_profile: std::mem::transmute::<*mut c_void, CreateProfile>(get(
                    ID_CREATE_PROFILE,
                )?),
                create_app: std::mem::transmute::<*mut c_void, CreateApp>(get(
                    ID_CREATE_APPLICATION,
                )?),
                set: std::mem::transmute::<*mut c_void, SetSetting>(get(ID_SET_SETTING)?),
                save: std::mem::transmute::<*mut c_void, OnSession>(get(ID_SAVE_SETTINGS)?),
            };
            let create = std::mem::transmute::<*mut c_void, CreateSession>(get(ID_CREATE_SESSION)?);
            let destroy = std::mem::transmute::<*mut c_void, OnSession>(get(ID_DESTROY_SESSION)?);
            let mut session = std::ptr::null_mut();
            let st = create(&mut session);
            if st != 0 || session.is_null() {
                return Err(WriteError::Refused("ouverture d'une session", st));
            }
            let out = f.write(session);
            destroy(session);
            out
        }
    }

    /// Les fonctions de NVAPI qui écrivent le profil.
    struct Writer {
        load: OnSession,
        find_app: FindApp,
        find_profile: FindProfile,
        create_profile: CreateProfile,
        create_app: CreateApp,
        set: SetSetting,
        save: OnSession,
    }

    impl Writer {
        /// # Safety
        /// `session` : une session ouverte ; les fonctions : celles de NVAPI.
        unsafe fn write(&self, session: *mut c_void) -> Result<bool, WriteError> {
            let ok = |step: &'static str, st: i32| {
                if st == 0 {
                    Ok(())
                } else {
                    Err(WriteError::Refused(step, st))
                }
            };
            ok("lecture des réglages", (self.load)(session))?;
            // Le programme a déjà un profil : c'est celui de son joueur (ou d'une version
            // d'avant), gardé tel quel.
            let mut exe = Box::new([0u16; TEXT]);
            unicode(EXE, &mut exe[..]);
            let mut found = std::ptr::null_mut();
            let mut app = zeroed::<Application>();
            app.version = version::<Application>(4);
            if (self.find_app)(session, exe.as_ptr(), &mut found, &mut *app) == 0
                && !found.is_null()
            {
                return Ok(false);
            }
            // Le profil du jeu : trouvé par son nom (écrit à moitié une autre fois), sinon créé.
            let mut name = Box::new([0u16; TEXT]);
            unicode(PROFILE, &mut name[..]);
            let mut profile = std::ptr::null_mut();
            if (self.find_profile)(session, name.as_ptr(), &mut profile) != 0 || profile.is_null() {
                let mut p = zeroed::<Profile>();
                p.version = version::<Profile>(1);
                p.name.copy_from_slice(&name[..]);
                profile = std::ptr::null_mut();
                ok(
                    "création du profil",
                    (self.create_profile)(session, &mut *p, &mut profile),
                )?;
            }
            // Le programme dans ce profil. Un pilote plus ancien que la structure de la version 4
            // (la ligne de commande en plus) prend celle de la version 2 : les mêmes champs au
            // début.
            let mut app = zeroed::<Application>();
            app.version = version::<Application>(4);
            app.app_name.copy_from_slice(&exe[..]);
            unicode(PROFILE, &mut app.friendly_name);
            let mut st = (self.create_app)(session, profile, &mut *app);
            if st == INCOMPATIBLE_STRUCT {
                app.version = APPLICATION_V2_SIZE | (2 << 16);
                st = (self.create_app)(session, profile, &mut *app);
            }
            ok("ajout du programme au profil", st)?;
            for (id, value) in PROFILE_SETTINGS {
                let mut s = zeroed::<Setting>();
                s.version = version::<Setting>(1);
                s.id = id;
                // NVDRS_DWORD_TYPE.
                s.kind = 0;
                s.current[..4].copy_from_slice(&value.to_le_bytes());
                ok("réglage du profil", (self.set)(session, profile, &mut *s))?;
            }
            ok(SAVE_STEP, (self.save)(session))?;
            Ok(true)
        }
    }

    /// Taille de `NVDRS_APPLICATION_V2` : les quatre premiers textes de la version 4, sans ses
    /// drapeaux ni sa ligne de commande.
    const APPLICATION_V2_SIZE: u32 = 8 + 4 * 2 * TEXT as u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le journal dit en clair ce qui retient les images : une synchronisation forcée, une
    /// limite d'images, et d'où vient chaque réglage.
    #[test]
    fn the_log_line_tells_what_holds_the_frames() {
        let l = line(
            "minelib.exe, le profil de ce programme",
            true,
            &[
                (VSYNC, 0x4781_4940, 2),
                (FRAME_LIMIT, 144, 0),
                (VRR_MODE, 2, 3),
                (PRERENDER, 0, 3),
                (LOW_LATENCY, 2, 2),
            ],
        );
        assert!(
            l.starts_with(
                "pilote NVIDIA (réglages lus dans « minelib.exe, le profil de ce programme ») : "
            ),
            "{l}"
        );
        assert!(l.contains("synchronisation verticale : FORCÉE (une image par rafraîchissement de l'écran) (réglages généraux)"), "{l}");
        assert!(
            l.contains("limite d'images du pilote : 144 IMAGES PAR SECONDE (profil du programme)"),
            "{l}"
        );
        assert!(
            l.contains("G-SYNC : en plein écran et en fenêtre (valeur d'usine)"),
            "{l}"
        );
        assert!(
            l.contains("images préparées d'avance : au choix du jeu"),
            "{l}"
        );
        assert!(l.contains("latence faible : ultra"), "{l}");
        // Rien de forcé : dit aussi, pour l'écarter.
        let l = line("X", true, &[(VSYNC, 0x6092_5292, 3), (FRAME_LIMIT, 0, 3)]);
        assert!(
            l.contains("synchronisation verticale : au choix du jeu")
                && l.contains("limite d'images du pilote : aucune"),
            "{l}"
        );
        // Une valeur inconnue : telle quelle.
        assert!(line("X", true, &[(VSYNC, 0x1234, 0)]).contains("0x1234"));
        assert!(line("X", true, &[]).contains("aucun réglage lisible"));
        // (v448) Sans profil pour le programme, ce qui est lu vient des réglages généraux : dit
        // ainsi (le journal du 5 décembre disait « profil du programme »).
        let general = line(
            "Base Profile, les réglages généraux",
            false,
            &[(FRAME_LIMIT, 144, 0)],
        );
        assert!(
            general
                .contains("limite d'images du pilote : 144 IMAGES PAR SECONDE (réglages généraux)"),
            "{general}"
        );
        // Hors de Windows (ou sans pilote NVIDIA) : rien.
        #[cfg(not(windows))]
        assert!(report().is_none());
    }

    /// (v472) « Profil NVIDIA pour le PC fixe » : le jeu écrit son profil quand les réglages
    /// généraux le brident (sa limite d'images à 144, ou une synchronisation forcée), jamais
    /// par-dessus le profil que s'est fait un joueur ; son profil coupe la limite et rend la
    /// synchronisation au jeu ; les droits d'administrateur ne sont demandés que pour un refus
    /// faute de droits.
    #[test]
    fn the_game_writes_its_own_profile_only_when_the_general_settings_hold_it() {
        let general = |read: Vec<(u32, u32, u32)>| Reading {
            own: false,
            read,
            line: String::new(),
        };
        // Son PC fixe (7 décembre) : synchronisation coupée de force, 144 images par seconde.
        let pc_fixe = general(vec![
            (VSYNC, 0x0841_6747, 0),
            (FRAME_LIMIT, 144, 0),
            (PRERENDER, 1, 0),
        ]);
        assert!(pc_fixe.limited());
        // Le même réglage dans le profil du programme : le choix de son joueur.
        assert!(!Reading {
            own: true,
            ..pc_fixe.clone()
        }
        .limited());
        // Une synchronisation forcée limite aussi (à la fréquence de l'écran, ou moins).
        for forced in VSYNC_FORCED {
            assert!(general(vec![(VSYNC, forced, 0), (FRAME_LIMIT, 0, 3)]).limited());
        }
        // Rien de forcé, coupée de force, rapide : rien ne limite.
        for free in [VSYNC_GAME, 0x0841_6747, 0x1888_8888] {
            assert!(!general(vec![(VSYNC, free, 3), (FRAME_LIMIT, 0, 3)]).limited());
        }
        assert!(!general(vec![]).limited());
        // (v496) Coupée de force : des images coupées en deux quoi que demande le jeu ; pas
        // quand c'est le choix du joueur dans le profil du programme, ni au choix du jeu.
        assert!(pc_fixe.tears());
        assert!(general(vec![(VSYNC, 0x0841_6747, 0), (FRAME_LIMIT, 0, 3)]).tears());
        assert!(!Reading {
            own: true,
            ..pc_fixe.clone()
        }
        .tears());
        for whole in [VSYNC_GAME, 0x1888_8888, 0x4781_4940] {
            assert!(!general(vec![(VSYNC, whole, 3)]).tears());
        }
        assert!(!general(vec![]).tears());
        // Le profil du jeu, tel que le journal le dira : plus de limite, la synchronisation au
        // choix du jeu.
        let own: Vec<_> = PROFILE_SETTINGS.iter().map(|&(id, v)| (id, v, 0)).collect();
        let l = line("Minelib, le profil de ce programme", true, &own);
        assert!(
            l.contains("limite d'images du pilote : aucune (profil du programme)"),
            "{l}"
        );
        assert!(
            l.contains("synchronisation verticale : au choix du jeu (profil du programme)"),
            "{l}"
        );
        assert!(!Reading {
            own: true,
            read: own,
            line: l
        }
        .limited());
        assert_eq!((PROFILE, EXE), ("Minelib", "minelib.exe"));
        // Les droits d'administrateur : pour un refus faute de droits seulement.
        assert!(WriteError::Refused("réglage du profil", -137).needs_admin());
        assert!(WriteError::Refused("création du profil", -175).needs_admin());
        assert!(WriteError::Refused(SAVE_STEP, -1).needs_admin());
        assert!(!WriteError::Refused("création du profil", -1).needs_admin());
        assert!(!WriteError::Refused("réglage du profil", -160).needs_admin());
        assert!(!WriteError::NoDriver.needs_admin());
        assert_eq!(
            WriteError::Refused(SAVE_STEP, -137).to_string(),
            "enregistrement refusé par le pilote (NVAPI -137)"
        );
        // Les noms dans les textes du pilote : terminés par un zéro, coupés au-delà.
        let mut t = [7u16; 8];
        unicode("Minelib", &mut t);
        assert_eq!(String::from_utf16_lossy(&t[..7]), "Minelib");
        assert_eq!(t[7], 0);
        unicode("minelib.exe", &mut t);
        assert_eq!(
            (String::from_utf16_lossy(&t[..7]), t[7]),
            ("minelib".into(), 0)
        );
        // Hors de Windows : rien à écrire.
        #[cfg(not(windows))]
        assert_eq!(write_profile(), Err(WriteError::NoDriver));
    }
}
