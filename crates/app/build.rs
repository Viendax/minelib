//! Pile du thread principal agrandie sous Windows (64 Mo réservés, pas alloués) : la
//! compilation des shaders par DirectX (compilateur FXC) se fait sur ce thread et peut
//! dépasser la pile par défaut de 1 Mo avec les gros shaders (reflets).
//!
//! Exporte aussi `NvOptimusEnablement` et `AmdPowerXpressRequestHighPerformance` (définis
//! dans `main.rs`) : sur un portable à deux cartes, les pilotes NVIDIA et AMD lancent alors
//! le jeu sur la carte dédiée avec leur profil « hautes performances ».

/// (v407) Chemin complet du logo (`assets/logo/minelib.ico` à la racine du dépôt), écrit
/// tel quel dans le fichier de ressources copié dans `OUT_DIR` : barres obliques inverses
/// doublées pour le compilateur de ressources de Windows.
fn icon_path() -> String {
    let crate_dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = crate_dir.parent().and_then(|p| p.parent()).unwrap_or(&crate_dir);
    let ico = root.join("assets").join("logo").join("minelib.ico");
    ico.display().to_string().replace('\\', "\\\\")
}

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    // (v482) iPhone : le fil principal n'a que 1 Mo de pile (8 Mo sur Mac), et tout le jeu y
    // tourne (fenêtre, rendu, traduction des shaders pour Metal) : 8 Mo, comme sur Mac. Le
    // noyau prend la taille écrite par l'éditeur de liens dans le programme (LC_MAIN).
    if target.contains("apple-ios") {
        println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x800000");
    }
    // (v489) Android : le son (cpal, par oboe, du C++) est lié à la bibliothèque C++ du NDK
    // sans sa moitié « abi » (`libc++_static.a` seule : il manquait `__cxa_pure_virtual`,
    // `operator new`, `__gxx_personality_v0`…). L'éditeur de liens ne dit rien d'un symbole
    // absent dans une bibliothèque partagée, et Android refusait de charger le jeu (« dlopen
    // failed: cannot locate symbol "__cxa_pure_virtual" ») : depuis la v477, le jeu ne
    // s'ouvrait sur aucun appareil Android (vu le 12 décembre dans l'émulateur). L'autre moitié
    // est liée ici, et plus aucun symbole absent n'est permis : la compilation échoue au lieu
    // de publier un jeu qui ne s'ouvre pas.
    if target.contains("android") {
        println!("cargo:rustc-link-lib=c++abi");
        println!("cargo:rustc-link-arg=-Wl,--no-undefined");
    }
    if target.contains("windows") {
        // Nom, éditeur et version dans l'exécutable (même numéro que `update::VERSION`).
        let update = std::fs::read_to_string("src/update.rs").unwrap_or_default();
        let version = update
            .lines()
            .find_map(|l| l.strip_prefix("pub const VERSION: u32 = "))
            .map(|v| v.trim_end_matches(';').trim().to_string())
            .unwrap_or_else(|| "0".into());
        println!("cargo:rerun-if-changed=src/update.rs");
        println!("cargo:rerun-if-changed=windows/minelib.rc");
        println!("cargo:rerun-if-changed=../../assets/logo/minelib.ico");
        let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("minelib.rc");
        let rc = std::fs::read_to_string("windows/minelib.rc").unwrap_or_default();
        let rc = rc.replace("@V@", &version).replace("@ICO@", &icon_path());
        std::fs::write(&out, rc).unwrap();
        if let Err(e) = embed_resource::compile(&out, embed_resource::NONE).manifest_optional() {
            println!("cargo:warning=informations de l'exécutable absentes : {e}");
        }
        if target.contains("msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:67108864");
            println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement,DATA");
            println!("cargo:rustc-link-arg-bins=/EXPORT:AmdPowerXpressRequestHighPerformance,DATA");
        } else {
            println!("cargo:rustc-link-arg-bins=-Wl,--stack,67108864");
            let def =
                std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("gpu_exports.def");
            std::fs::write(&def, "EXPORTS\n    NvOptimusEnablement DATA\n    AmdPowerXpressRequestHighPerformance DATA\n").unwrap();
            println!("cargo:rustc-link-arg-bins={}", def.display());
        }
    }
}
