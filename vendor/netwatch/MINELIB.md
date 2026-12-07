# netwatch 0.19.3, retouché pour Minelib (v482)

Copie de `netwatch` 0.19.3 (crates.io, licence MIT ou Apache-2.0 au choix, comme le dit son
`Cargo.toml` ; le paquet ne contient pas de fichier de licence), utilisée à la place de
l'original par `[patch.crates-io]` dans le `Cargo.toml` du dépôt. netwatch suit les cartes et
routes réseau pour iroh (connexions entre joueurs).

## Pourquoi

Viendax, 7 décembre 2026 : « install minelib aussi sur mon ios », « ios d'abord ». netwatch
0.19.3 ne compilait pas pour l'iPhone (`aarch64-apple-ios`) : il lit les constantes de la table
de routage (`RTM_*`, `RTAX_*`, `RTF_GATEWAY`, `RTF_IFSCOPE`, `RTA_IFP`) dans `libc`, qui ne les
définit que pour macOS (le SDK de l'iPhone n'a pas `net/route.h`). netwatch 0.20 a corrigé ça en
les définissant lui-même, mais iroh 1.4 demande netwatch 0.19.

## Ce qui change

La correction de netwatch 0.20, reprise telle quelle, chaque endroit marqué « (minelib) » :

- `src/interfaces/bsd/macos.rs` : les constantes, définies dans le module (mêmes valeurs que
  celles de `libc` sur Mac), et utilisées à la place de `libc::RTM_*` ;
- `src/interfaces/bsd.rs` : elles viennent de ce module au lieu de `libc` (réexportées pour le
  suivi du réseau) ;
- `src/netmon/bsd.rs` : `RTAX_DST`, `RTAX_IFP` et `RTM_MISS` de même.

Mêmes valeurs que `libc` sur Mac : rien ne change pour le jeu sur Mac.

Et dans `src/lib.rs`, `#![allow(deprecated)]` : Cargo montre les avertissements d'une copie
locale (pas ceux d'un paquet de crates.io) ; celui-ci, une méthode dépréciée de noq-udp appelée
par netwatch 0.19.3, est celui de l'original.

## Quand l'enlever

Au passage à une version d'iroh qui demande netwatch 0.20 ou plus : enlever la ligne
`netwatch` de `[patch.crates-io]` et ce dossier.
