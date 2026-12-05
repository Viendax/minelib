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

// (Hors de Windows, seul l'essai se sert de la mise en phrase.)
#![cfg_attr(not(windows), allow(dead_code))]

/// Une ligne pour le journal ; `None` : pas de pilote NVIDIA (ou pas sous Windows).
pub fn report() -> Option<String> {
    #[cfg(windows)]
    {
        win::report()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Ce que vaut un réglage, en clair (`raw` : sa valeur dans le profil).
fn tell(id: u32, raw: u32) -> String {
    match (id, raw) {
        (VSYNC, 0x6092_5292) => "au choix du jeu".into(),
        (VSYNC, 0x0841_6747) => "coupée de force".into(),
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
    use super::{line, SETTINGS};
    use std::ffi::{c_char, c_void};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    type QueryInterface = unsafe extern "C" fn(u32) -> *mut c_void;
    type Init = unsafe extern "C" fn() -> i32;
    type CreateSession = unsafe extern "C" fn(*mut *mut c_void) -> i32;
    type OnSession = unsafe extern "C" fn(*mut c_void) -> i32;
    type GetProfile = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> i32;
    type FindApp =
        unsafe extern "C" fn(*mut c_void, *const u16, *mut *mut c_void, *mut Application) -> i32;
    type GetSetting = unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut Setting) -> i32;
    type GetProfileInfo = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut Profile) -> i32;

    // `nvapi_interface.h`.
    const ID_INITIALIZE: u32 = 0x0150_e828;
    const ID_CREATE_SESSION: u32 = 0x0694_d52e;
    const ID_DESTROY_SESSION: u32 = 0xdad9_cff8;
    const ID_LOAD_SETTINGS: u32 = 0x375d_bd6b;
    const ID_GET_BASE_PROFILE: u32 = 0xda84_66a0;
    const ID_FIND_APPLICATION: u32 = 0xeee5_66b2;
    const ID_GET_SETTING: u32 = 0x73bf_8338;
    const ID_GET_PROFILE_INFO: u32 = 0x61cd_6fd6;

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

    pub fn report() -> Option<String> {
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

    /// # Safety
    /// `session` : une session ouverte ; les fonctions : celles de NVAPI.
    unsafe fn read(
        session: *mut c_void,
        load: OnSession,
        base: GetProfile,
        find: FindApp,
        setting: GetSetting,
        info: GetProfileInfo,
    ) -> String {
        let st = load(session);
        if st != 0 {
            return format!("pilote NVIDIA : réglages illisibles (erreur {st})");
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
                return format!("pilote NVIDIA : profil illisible (erreur {st})");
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
        line(&name, own, &found)
    }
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
}
