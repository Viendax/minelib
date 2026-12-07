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
