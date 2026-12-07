# netdev 0.46.3, retouché pour Minelib (v482)

Copie de `netdev` 0.46.3 (crates.io, licence MIT, fichier `LICENSE` ici), utilisée à la place de
l'original par `[patch.crates-io]` dans le `Cargo.toml` du dépôt. netdev liste les cartes
réseau ; iroh s'en sert (par `netwatch`) pour les connexions entre joueurs.

## Pourquoi

Viendax, 7 décembre 2026 : « install minelib aussi sur mon ios », « avec cette méthode »
(l'appli installée par iloader), « ios d'abord ». netdev 0.46.3 ne compilait pas pour l'iPhone
(`aarch64-apple-ios`) : son code pour les systèmes d'Apple lit `libc::in6_ifreq`, que `libc`
0.2 ne définit que pour macOS. Les versions suivantes de netdev (jusqu'à 0.48.1) ont le même
code, et iroh 1.4 demande netdev 0.46.

## Ce qui change

Un seul fichier, `src/os/darwin/ipv6_addr_flags.rs`, marqué « (minelib) » : la structure
`in6_ifreq` du noyau Darwin (<netinet6/in6_var.h>) y est définie (`In6Ifreq`, 288 octets, la
taille que porte la requête `SIOCGIFAFLAG_IN6`), au lieu de celle de `libc`. Même mémoire
que celle de `libc` sur Mac : rien ne change pour le jeu sur Mac.

## Quand l'enlever

Quand `libc` définira `in6_ifreq` pour iOS, ou quand netdev cessera de s'en servir : enlever
la ligne `netdev` de `[patch.crates-io]` et ce dossier.
