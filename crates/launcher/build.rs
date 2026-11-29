//! Nom, éditeur et description dans l'exécutable du lanceur (Propriétés → Détails sous
//! Windows) : un exécutable qui dit ce qu'il est est moins souvent pris pour un virus.
//! (v407) Et son icône : le logo (`assets/logo/minelib.ico`).

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rerun-if-changed=windows/launcher.rc");
    println!("cargo:rerun-if-changed=../../assets/logo/minelib.ico");
    println!("cargo:rerun-if-changed=../../assets/logo/minelib_lanceur.png");
    if target.contains("windows") {
        // Le fichier de ressources est copié dans `OUT_DIR` avec le chemin complet de
        // l'icône (barres obliques inverses doublées pour le compilateur de Windows).
        let crate_dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let root = crate_dir.parent().and_then(|p| p.parent()).unwrap_or(&crate_dir);
        let ico = root.join("assets").join("logo").join("minelib.ico");
        let ico = ico.display().to_string().replace('\\', "\\\\");
        let rc = std::fs::read_to_string("windows/launcher.rc").unwrap_or_default();
        let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("launcher.rc");
        std::fs::write(&out, rc.replace("@ICO@", &ico)).unwrap();
        if let Err(e) = embed_resource::compile(&out, embed_resource::NONE).manifest_optional() {
            println!("cargo:warning=informations de l'exécutable absentes : {e}");
        }
    }
}
