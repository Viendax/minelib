# winit 0.30.13, retouché pour Minelib (v502)

Copie de `winit` 0.30.13 (crates.io, licence Apache-2.0, fichier `LICENSE` ici ; sans ses
exemples, ses essais ni sa documentation), utilisée à la place de l'original par
`[patch.crates-io]` dans le `Cargo.toml` du dépôt. winit ouvre la fenêtre du jeu et lui donne le
clavier, la souris et les doigts, sur tous les systèmes.

## Pourquoi

Viendax, 12 décembre 2026 : « le jeu doit supporter manette et clavier souris », « les appareils
mobiles ne doivent pas être laissés pour compte sur une option du jeu ou sur manette ». Sur
Android, winit 0.30 ne donne rien d'une manette : pire, il faisait de chaque mouvement d'un
stick un doigt posé sur l'écran (à l'endroit des valeurs du stick, en haut à gauche : le bouton
« pause » des commandes tactiles), et des boutons de la manette des touches inconnues. Aucune
version de winit ne lit les manettes (son ticket est ouvert depuis des années).

## Ce qui change

Deux fichiers, marqués « (minelib) » :

- `src/platform_impl/android/mod.rs` : les mouvements dont la source est une manette (classe
  « joystick », appareil « gamepad ») ne deviennent plus des doigts : leurs axes (sticks, croix,
  gâchettes) sont gardés ; les touches d'une manette (A, B, X, Y, L1, R1, L2, R2, clics des
  sticks, Start, Select, Mode, et la croix quand elle vient d'une manette) sont gardées comme
  boutons et ne vont plus au clavier. Le module `manette` les garde.
- `src/platform/android.rs` : `gamepad()`, que lit le jeu (`crates/platform/src/manette.rs`).

Rien ne change sur les autres systèmes : ce code n'y est pas compilé.

## Quand l'enlever

Quand winit donnera les manettes sur Android (ou que le jeu les lira autrement) : enlever la ligne
`winit` de `[patch.crates-io]` et ce dossier.
