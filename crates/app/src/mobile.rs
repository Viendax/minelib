//! (v477) Téléphones et tablettes : le lancement Android (`android_main`), (v482) celui de
//! l'iPhone (`ios_start`), et ce qui y manque encore (presse-papier). Sur PC, ce module est
//! vide.

/// Presse-papier sur téléphone : pas encore (copier / coller du tchat, capture d'écran copiée).
/// Mêmes noms que la crate `arboard` (utilisée sur PC), pour que le reste du jeu n'ait rien à
/// changer : tout répond « pas disponible », et le jeu le note au journal comme une erreur de
/// presse-papier ordinaire.
#[cfg(any(target_os = "android", target_os = "ios"))]
#[allow(dead_code)]
pub mod arboard {
    use std::borrow::Cow;

    /// « Pas disponible sur téléphone ».
    #[derive(Debug)]
    pub struct Error;

    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("presse-papier pas encore disponible sur téléphone")
        }
    }

    impl std::error::Error for Error {}

    /// Une image RGBA, comme `arboard::ImageData`.
    pub struct ImageData<'a> {
        pub width: usize,
        pub height: usize,
        pub bytes: Cow<'a, [u8]>,
    }

    pub struct Clipboard;

    impl Clipboard {
        pub fn new() -> Result<Self, Error> {
            Err(Error)
        }
        pub fn set_text<'a, T: Into<Cow<'a, str>>>(&mut self, _text: T) -> Result<(), Error> {
            Err(Error)
        }
        pub fn get_text(&mut self) -> Result<String, Error> {
            Err(Error)
        }
        pub fn set_image(&mut self, _image: ImageData) -> Result<(), Error> {
            Err(Error)
        }
    }
}

/// Pile de 64 Mo pour le fil où Android lance le jeu, comme le fil principal sous Windows
/// (`build.rs`) et chaque fil du jeu (`main`) : Android le crée avec la pile par défaut de Rust
/// (2 Mo). Rust lit `RUST_MIN_STACK` à la création de son premier fil : on la pose donc au
/// chargement de la bibliothèque (`.init_array`), avant qu'Android ne crée ce fil. Réservés,
/// pris seulement s'ils servent.
#[cfg(target_os = "android")]
#[used]
#[link_section = ".init_array"]
static BIG_STACK: extern "C" fn() = {
    extern "C" fn set_big_stack() {
        if std::env::var_os("RUST_MIN_STACK").is_none() {
            std::env::set_var("RUST_MIN_STACK", (64usize << 20).to_string());
        }
    }
    set_big_stack
};

/// (v489) `syncfs` n'est dans la bibliothèque C d'Android que depuis Android 9 (API 28), et le
/// jeu est fait pour Android 8 (API 26) : iroh-blobs l'appelle (il prend Android pour un Linux),
/// et sans elle Android refuserait de charger le jeu sur un appareil sous Android 8. Trouvé le
/// 12 décembre en interdisant tout symbole absent à l'édition des liens (`build.rs`). Le noyau,
/// lui, la connaît depuis toujours sur ces appareils : la voici, par son appel système.
#[cfg(target_os = "android")]
mod syncfs_android {
    use std::os::raw::{c_int, c_long};

    extern "C" {
        fn syscall(num: c_long, ...) -> c_long;
    }

    #[cfg(target_arch = "aarch64")]
    const SYS_SYNCFS: c_long = 267;
    #[cfg(target_arch = "x86_64")]
    const SYS_SYNCFS: c_long = 306;

    /// # Safety
    /// Comme `syncfs(2)` : `fd` est un descripteur de fichier ouvert (ou l'appel échoue).
    #[no_mangle]
    pub unsafe extern "C" fn syncfs(fd: c_int) -> c_int {
        syscall(SYS_SYNCFS, fd) as c_int
    }
}

/// Point d'entrée Android : la « NativeActivity » charge `libminelib.so` et appelle cette
/// fonction sur un fil à elle.
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // Les données : le dossier privé de l'appli (ni carte SD, ni câble USB, ni autre appli :
    // comptes, clé du propriétaire et mondes y sont à l'abri, au moins autant que sur PC).
    let internal = app.internal_data_path();
    if let Some(dir) = &internal {
        minelib_assets::set_data_dir(dir.clone());
    }
    // Les journaux du lancement d'avant, recopiés là où un PC les lit par câble USB
    // (Android/data/io.github.viendax.minelib/files/logs) : seulement les journaux, jamais les
    // comptes ni la clé du propriétaire, qui restent dans le dossier privé.
    if let (Some(from), Some(to)) = (&internal, app.external_data_path()) {
        copy_logs(&from.join("logs"), &to.join("logs"));
    }
    // L'empreinte de l'appareil (même sécurité que sur PC : fichiers de connexion liés à
    // l'appareil, ban de machine possible).
    match android_id() {
        Ok(id) if !id.is_empty() => minelib_net::hw::set_device_id(id),
        Ok(_) => note(&internal, "Android : ANDROID_ID vide"),
        Err(e) => note(&internal, &format!("Android : ANDROID_ID illisible : {e}")),
    }
    // Le vérificateur HTTPS du système, comme sur PC (sans lui, toute connexion HTTPS
    // échouerait) : il passe par la machine Java d'Android.
    if let Err(e) = https_verifier() {
        note(&internal, &format!("Android : vérificateur HTTPS non prêt : {e}"));
    }
    // L'écran reste allumé pendant le jeu : éteint, Android détruirait la surface et le jeu se
    // fermerait (voir `suspended` dans la plateforme).
    {
        use winit::platform::android::activity::WindowManagerFlags;
        app.set_window_flags(WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
    }
    // (v490) Le clavier à l'écran passe par l'activité Java du jeu (`android/jeu/src`, `Jeu`) :
    // elle reçoit ce que tape n'importe quel clavier, sans la zone de saisie en plein écran
    // qu'Android ouvre en paysage.
    let _ = APPLI.set(app.clone());
    minelib_platform::set_keyboard_hook(android_clavier);
    minelib_platform::set_android_app(app);
    if let Err(e) = crate::main() {
        log::error!("le jeu s'arrête sur une erreur : {e:#}");
    }
    // Un processus neuf à chaque lancement : Android rappellerait `android_main` dans le même
    // processus, avec les réglages globaux du lancement d'avant déjà posés.
    std::process::exit(0);
}

/// Appelle `f` avec la machine Java d'Android et l'appli (le `Context`).
#[cfg(target_os = "android")]
fn java<T>(
    f: impl FnOnce(&mut jni::Env, jni::objects::JObject) -> Result<T, jni::errors::Error>,
) -> Result<T, String> {
    let ctx = ndk_context::android_context();
    // SAFETY : `ndk_context` est posé par android-activity avant `android_main` : la machine
    // Java et l'appli vivent autant que le processus.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY : une référence globale tenue par android-activity (jamais libérée ici).
        let context = unsafe { jni::objects::JObject::from_raw(env, ctx.context().cast()) };
        f(env, context)
    })
    .map_err(|e: jni::errors::Error| e.to_string())
}

/// (v490) L'appli Android du jeu, gardée pour atteindre son activité Java (`Jeu`). Le `Context`
/// de `java` est l'application, pas l'activité : `Jeu.bords` n'y existe pas (« Method not
/// found: bords ()[I » au premier essai dans l'émulateur).
#[cfg(target_os = "android")]
static APPLI: std::sync::OnceLock<winit::platform::android::activity::AndroidApp> =
    std::sync::OnceLock::new();

/// (v490) Appelle `f` avec la machine Java d'Android et l'activité du jeu (`Jeu`,
/// android/jeu/src).
#[cfg(target_os = "android")]
pub(crate) fn java_activite<T>(
    f: impl FnOnce(&mut jni::Env, jni::objects::JObject) -> Result<T, jni::errors::Error>,
) -> Result<T, String> {
    let app = APPLI.get().ok_or("l'activité n'est pas encore là")?;
    let ctx = ndk_context::android_context();
    // SAFETY : comme dans `java` ; la référence de l'activité est tenue par android-activity
    // tant que son `AndroidApp` vit, et `APPLI` en garde un pour toujours.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| {
        let activite =
            unsafe { jni::objects::JObject::from_raw(env, app.activity_as_ptr().cast()) };
        f(env, activite)
    })
    .map_err(|e: jni::errors::Error| e.to_string())
}

/// (v490) Le clavier à l'écran est-il demandé ? (Tant qu'il l'est, le jeu lit ce qu'il tape.)
#[cfg(target_os = "android")]
static CLAVIER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v490) Ouvre ou ferme le clavier à l'écran, par l'activité Java du jeu (`Jeu.clavier`).
#[cfg(target_os = "android")]
fn android_clavier(ouvert: bool) {
    use jni::objects::JValue;
    use jni::{jni_sig, jni_str};
    CLAVIER.store(ouvert, std::sync::atomic::Ordering::Relaxed);
    let fait = java_activite(|env, activite| {
        let r = env.call_method(
            &activite,
            jni_str!("clavier"),
            jni_sig!("(Z)V"),
            &[JValue::Bool(ouvert)],
        );
        if r.is_err() {
            // (Une activité sans cette méthode : l'erreur Java ne doit pas rester en suspens.)
            env.exception_clear();
        }
        r.map(|_| ())
    });
    if let Err(e) = fait {
        log::warn!("Android : clavier à l'écran : {e}");
    }
}

/// (v490) À chaque image, sur Android : ce que le clavier à l'écran a tapé (`Jeu.texte`) va aux
/// champs de texte ; et, une fois par seconde, les bords que prennent l'encoche de la caméra et
/// les gestes du système (`Jeu.bords`) vont à la plateforme, qui y range les interfaces
/// (`minelib_platform::safe_insets`) et n'écoute pas un doigt posé dans la zone des gestes.
#[cfg(target_os = "android")]
pub fn android_frame(size: (u32, u32)) {
    use jni::objects::{JIntArray, JString};
    use jni::{jni_sig, jni_str};
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static IMAGES: AtomicU32 = AtomicU32::new(0);
    let n = IMAGES.fetch_add(1, Relaxed);
    if CLAVIER.load(Relaxed) {
        let tape = java_activite(|env, activite| {
            let t = env.call_method(
                &activite,
                jni_str!("texte"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            );
            let t = match t {
                Ok(t) => t.l()?,
                Err(e) => {
                    env.exception_clear();
                    return Err(e);
                }
            };
            // SAFETY : `texte` rend une chaîne Java (jamais null).
            let t = unsafe { JString::from_raw(env, t.into_raw()) };
            t.try_to_string(env)
        });
        if let Ok(t) = tape {
            if !t.is_empty() {
                minelib_platform::push_text(&t);
            }
        }
    }
    // (Dix fois par seconde tant que le clavier est demandé : sa hauteur vient avec.)
    if n % 60 == 0 || (CLAVIER.load(Relaxed) && n % 6 == 0) {
        let bords = java_activite(|env, activite| {
            let b = env.call_method(&activite, jni_str!("bords"), jni_sig!("()[I"), &[]);
            let b = match b {
                Ok(b) => b.l()?,
                Err(e) => {
                    env.exception_clear();
                    return Err(e);
                }
            };
            // SAFETY : `bords` rend un tableau de neuf entiers.
            let b = unsafe { JIntArray::from_raw(env, b.into_raw()) };
            let mut v = [0i32; 9];
            b.get_region(env, 0, &mut v)?;
            Ok(v)
        });
        if let Err(e) = &bords {
            // (Une fois : la raison, pour le journal d'un téléphone où les bords ne viennent pas.)
            static DIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !DIT.swap(true, Relaxed) {
                log::warn!("bords de l'écran : pas lus ({e})");
            }
        }
        if let Ok(v) = bords {
            let f = v.map(|x| x.max(0) as f32);
            // Les gestes du système au bas de l'écran (la pilule de navigation) : toute la
            // largeur, sur la hauteur qu'Android leur réserve. Rien de l'interface n'y est mis
            // non plus (le bord sûr du bas va jusque-là) : un bouton posé là ne répondrait pas,
            // un doigt parti de cette zone ne commandant rien.
            minelib_platform::set_safe_insets([f[0], f[1], f[2], f[3].max(f[7])]);
            minelib_platform::set_gesture_zone(0.0, size.0 as f32, f[7]);
            minelib_platform::set_keyboard_inset(f[8]);
        }
    }
}

/// `ANDROID_ID` : propre à l'appareil, à l'utilisateur et à la clé de signature de l'appli
/// (Android 8 et plus) ; il ne change qu'à une remise à zéro de l'appareil.
#[cfg(target_os = "android")]
fn android_id() -> Result<Vec<u8>, String> {
    use jni::objects::{JString, JValue};
    use jni::{jni_sig, jni_str};
    java(|env, context| {
        let resolver = env
            .call_method(
                &context,
                jni_str!("getContentResolver"),
                jni_sig!("()Landroid/content/ContentResolver;"),
                &[],
            )?
            .l()?;
        let key = env.new_string("android_id")?;
        let id = env
            .call_static_method(
                jni_str!("android/provider/Settings$Secure"),
                jni_str!("getString"),
                jni_sig!("(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;"),
                &[JValue::Object(&resolver), JValue::Object(&key)],
            )?
            .l()?;
        // SAFETY : `getString` rend une chaîne Java (ou null, refusé par `try_to_string`).
        let id = unsafe { JString::from_raw(env, id.into_raw()) };
        Ok(id.try_to_string(env)?.into_bytes())
    })
}

/// Le vérificateur HTTPS du système (`rustls-platform-verifier`) : son petit morceau Java est
/// dans l'APK (`android/`).
#[cfg(target_os = "android")]
fn https_verifier() -> Result<(), String> {
    java(rustls_platform_verifier::android::init_with_env)
}

/// (v482) Lancement sur iPhone et iPad, au tout début de `main` (avant le journal de ce
/// lancement) : l'empreinte de l'appareil, et les journaux des lancements d'avant recopiés dans
/// `Documents/logs`, que l'app Fichiers montre (« Sur mon iPhone › Minelib », grâce à
/// `UIFileSharingEnabled` dans ios/Info.plist) : seulement les journaux, jamais les comptes ni
/// la clé du propriétaire, qui restent dans Library/Application Support (`minelib_assets`).
#[cfg(target_os = "ios")]
pub fn ios_start() {
    // Même sécurité que sur PC et Android (fichiers de connexion liés à l'appareil, ban de
    // machine possible) : `identifierForVendor`, propre à l'appareil et à l'éditeur de l'appli.
    match identifier_for_vendor() {
        Some(id) if !id.is_empty() => minelib_net::hw::set_device_id(id.into_bytes()),
        _ => eprintln!("iPhone : identifierForVendor illisible"),
    }
    ios_logs_readable();
}

/// (v524) Les journaux recopiés dans `Documents/logs`, que l'app Fichiers montre : au lancement
/// (`ios_start`, ceux d'avant), et quand l'appli passe en arrière-plan (`Game::on_pause`, celui
/// de ce lancement aussi) : un lancement qui bloque se lit sans relancer le jeu.
#[cfg(target_os = "ios")]
pub fn ios_logs_readable() {
    if let Some(home) = std::env::var_os("HOME") {
        let readable = std::path::PathBuf::from(home)
            .join("Documents")
            .join("logs");
        copy_logs(&minelib_assets::data_dir().join("logs"), &readable);
    }
}

/// `[[UIDevice currentDevice] identifierForVendor].UUIDString` : le même pour toutes les
/// applis d'un même éditeur sur l'appareil ; il ne change que si elles sont toutes supprimées.
#[cfg(target_os = "ios")]
fn identifier_for_vendor() -> Option<String> {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    objc2::rc::autoreleasepool(|_| {
        // SAFETY : méthodes de UIKit et Foundation appelées avec leurs types d'Apple ; chaque
        // objet rendu est vérifié non nul, et gardé par le bassin d'autolibération le temps de
        // la lecture (la chaîne UTF-8 est recopiée avant sa fin).
        unsafe {
            let device: *mut AnyObject = msg_send![class!(UIDevice), currentDevice];
            if device.is_null() {
                return None;
            }
            let uuid: *mut AnyObject = msg_send![device, identifierForVendor];
            if uuid.is_null() {
                return None;
            }
            let text: *mut AnyObject = msg_send![uuid, UUIDString];
            if text.is_null() {
                return None;
            }
            let utf8: *const std::os::raw::c_char = msg_send![text, UTF8String];
            if utf8.is_null() {
                return None;
            }
            Some(
                std::ffi::CStr::from_ptr(utf8)
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    })
}

/// Recopie les journaux (sans dossiers) d'un dossier dans l'autre.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn copy_logs(from: &std::path::Path, to: &std::path::Path) {
    let Ok(dir) = std::fs::read_dir(from) else { return };
    if std::fs::create_dir_all(to).is_err() {
        return;
    }
    for entry in dir.flatten() {
        let path = entry.path();
        if path.is_file() {
            let _ = std::fs::copy(&path, to.join(entry.file_name()));
        }
    }
}

/// Une ligne dans `logs/android.txt` (avant que le journal du jeu ne soit ouvert ; recopiée
/// vers le dossier lisible au lancement suivant, voir `copy_logs`).
#[cfg(target_os = "android")]
fn note(internal: &Option<std::path::PathBuf>, line: &str) {
    use std::io::Write;
    let Some(dir) = internal else { return };
    let logs = dir.join("logs");
    let _ = std::fs::create_dir_all(&logs);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join("android.txt"))
    {
        let _ = writeln!(f, "{line}");
    }
}
