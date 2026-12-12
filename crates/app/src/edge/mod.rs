//! (v261) Le navigateur des écrans : **Edge (WebView2)**, dans ce même programme
//! (`minelib.exe --navigateur-edge …`, lancé à part par le jeu).
//!
//! Choix du propriétaire (24/11/2026) : « Edge pour tout ». Le Chromium de l'ancien
//! navigateur (`crates/browser`, CEF) n'avait pas les codecs H.264 et AAC (brevets) : ni
//! Twitch, ni Vimeo, ni Dailymotion. Edge les a, sous licence de Microsoft, et il est déjà
//! dans Windows 10 et 11 : plus rien à télécharger pour les amis, et le navigateur est
//! toujours à la version du jeu (c'est le même programme).
//!
//! Le protocole avec le jeu est celui de l'ancien navigateur (`proto`), les scripts des pages
//! aussi (`scripts`, adaptés), comme le filtre (`filtre`, le même fichier) et le volume
//! (`volume`).

#[path = "../../../browser/src/filtre.rs"]
#[allow(dead_code)]
pub mod filtre;
// (Sur Android, `android.rs` n'en prend qu'une partie : le reste est à Edge.)
#[cfg_attr(not(windows), allow(dead_code))]
pub mod proto;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod scripts;
// (v502) Le DNS familial de Cloudflare, pour les deux navigateurs ; (v515) et l'iPhone.
#[cfg(any(windows, target_os = "android", target_os = "ios"))]
mod famille;
// (v502) Le navigateur des écrans sur Android : un WebView par écran
// (android/jeu/src/…/Ecrans.java), dans le jeu même.
#[cfg(target_os = "android")]
pub mod android;
// (v502) Ses calculs sans Android, essayés sur PC.
#[cfg(any(target_os = "android", test))]
mod android_outils;
// (v515) Le navigateur des écrans sur iPhone et iPad : un WKWebView par écran, dans le jeu même.
#[cfg(target_os = "ios")]
pub mod ios;
// (v515) Ce que ses pages reçoivent en JavaScript (souris, clavier, plein écran), essayé sur PC.
#[cfg(any(target_os = "ios", test))]
mod ios_js;
#[path = "../../../browser/src/volume.rs"]
#[allow(dead_code)]
mod volume;
#[cfg(windows)]
mod win;

/// L'argument qui fait de ce programme le navigateur des écrans.
pub const ARG: &str = "--navigateur-edge";

/// Code de sortie : Edge WebView2 n'est pas installé.
pub const SANS_WEBVIEW2: i32 = 3;

/// Le navigateur : rend son code de sortie.
pub fn main(args: Vec<String>) -> i32 {
    let opts = proto::Options::parse(args.into_iter());
    #[cfg(windows)]
    {
        win::main(opts)
    }
    #[cfg(not(windows))]
    {
        let _ = opts;
        eprintln!("navigateur Edge : seulement sous Windows");
        1
    }
}
