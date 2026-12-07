//! (v477) Le programme du jeu : `minelib.exe` sous Windows, `minelib` ailleurs. Tout le jeu est
//! dans la bibliothèque `minelib` (`main.rs`, à sa place), que ce programme lance ; Android
//! charge la même bibliothèque directement (voir `mobile.rs`).

// Windows : pas de fenêtre de console à côté du jeu (le journal va dans .minelib/logs).
#![cfg_attr(windows, windows_subsystem = "windows")]

/// Portables à deux cartes : demande aux pilotes NVIDIA (Optimus) et AMD (PowerXpress) de
/// lancer le jeu sur la carte dédiée (exportés par `build.rs`, qui ne touche qu'au programme).
#[cfg(windows)]
#[no_mangle]
#[used]
pub static NvOptimusEnablement: u32 = 1;
#[cfg(windows)]
#[no_mangle]
#[used]
pub static AmdPowerXpressRequestHighPerformance: u32 = 1;

fn main() -> anyhow::Result<()> {
    minelib::main()
}
