# noq-proto 1.4.0, retouché pour Minelib (v504)

Copie de `noq-proto` 1.4.0 (crates.io, licence MIT ou Apache-2.0 au choix : `LICENSE-MIT`,
`LICENSE-APACHE`), utilisée à la place de l'original par `[patch.crates-io]` dans le
`Cargo.toml` du dépôt. noq-proto est le cœur du QUIC d'iroh : toutes les connexions entre
joueurs (tunnels, voie iroh des parties FPS, voix, cartes) passent par lui.

## Pourquoi

Viendax, 12 décembre 2026, fichier de tâches « Réseau-Sécu », point 11 : mettre les accusés de
réception de l'hôte dans ses mises à jour, « il faudrait modifier le QUIC d'iroh (noq-proto…)
… fais ça et gratte ce qu'on peut gratter grâce à ça sur le mode de jeu ».

L'hôte d'une partie envoie à chaque invité une mise à jour toutes les quelques millisecondes
(des datagrammes QUIC, la voie iroh de la v485), et chaque invité lui envoie ses entrées aussi
souvent. Dans noq-proto 1.4.0, un accusé de réception qui devient dû (le nombre de paquets reçus
atteint, ou le délai écoulé) part tout de suite : presque toujours dans un paquet à lui, parce
que rien d'autre n'attend à cet instant. Mesuré sur le vrai réseau le 12 décembre (9 invités) :
l'hôte envoyait 1 421 paquets par seconde, dont environ 100 qui ne portaient qu'un accusé de
réception. Par les serveurs relais d'iroh, qui comptent 34 octets en plus par paquet, chacun
coûte autant qu'une mise à jour.

## Ce qui change

Un accusé de réception que noq-proto enverrait quand son minuteur `max_ack_delay` sonne (sans
urgence) devient dû un peu plus tôt, et attend jusqu'à ce même instant un paquet qui part de
toute façon (une mise à jour), pour partir dedans (quelques octets au lieu d'un paquet). Si
rien ne part à temps, il part seul exactement quand il serait parti avant : **jamais plus tard
qu'avant, jamais plus tard que promis à l'autre bout** (`max_ack_delay` après le plus ancien
paquet pas encore accusé, RFC 9000, 13.2.1 ; l'autre bout s'en sert pour voir les pertes et
mesurer l'aller-retour).

« Un peu plus tôt » : `set_ack_hold` au moins (16 ms dans le jeu : une mise à jour à 64 par
seconde), ou un quart de plus que l'écart habituel entre deux paquets que la connexion envoie
(lissé ; à 32 mises à jour par seconde, 39 ms), pour qu'il en parte un à temps. Si c'est tout
le délai ou plus (une connexion qui envoie rarement), l'accusé est dû tout de suite et attend
jusqu'à la fin du délai. Dans le jeu, les accusés deviennent dus surtout par ce minuteur (v485 :
24 paquets ou l'aller-retour, environ 80 ms par les serveurs relais).

Jamais retenu, comme avant : ce que noq-proto envoie tout de suite (le nombre de paquets reçus
atteint : un téléchargement, dont les accusés règlent le débit ; un paquet reçu dans le
désordre : une perte possible ; un accusé demandé explicitement : IMMEDIATE_ACK, une marque de
congestion, chemins abandonnés ; la poignée de main). L'un d'eux, pendant une retenue, la
finit.

Chaque endroit est marqué « (minelib) » :

- `src/minelib.rs` (nouveau) : `set_ack_hold` (pour tout le programme ; 0, la valeur de départ :
  comme l'original) ;
- `src/lib.rs` : le module, `set_ack_hold` exporté ;
- `src/connection/spaces.rs` : `PendingAcks::held_until`, `hold`, `is_held`, `wants_packet` ;
  `packet_received` et `on_max_ack_delay_timeout` reçoivent la fenêtre et `max_ack_delay`, et
  rendent quand armer le minuteur ; `PacketSpace::can_send` demande `wants_packet` (un accusé
  retenu ne fait pas partir de paquet à lui seul ; il est quand même écrit dans un paquet qui
  part) ;
- `src/connection/mod.rs` : `Connection::ack_ride_last`, `ack_ride_gap`, `ack_window`,
  `note_sent_for_acks`, le minuteur `MaxAckDelay` armé là où ils le disent, la vérification (en
  mode débogage) des paquets qui ne portent qu'un accusé ;
- `src/connection/packet_builder.rs` : `note_sent_for_acks` à chaque paquet qui demande un
  accusé ;
- un essai : `connection::spaces::tests::pending_acks_are_held_for_the_next_packet`.

Rien ne change sur le fil pour l'autre bout : seulement le moment où part un accusé de
réception, et dans quel paquet. Un jeu d'avant en face ne voit aucune différence.

## Vérifié

- Les 448 essais de noq-proto lui-même passent, sans retenue et avec 16 ms de retenue sur
  toutes les connexions (pas seulement celles du jeu). Avec 100 ms ou 1 s, un seul change :
  `tests::multipath::path_open_challenge_lost`, qui attend un ordre exact des minuteurs (le
  chemin s'ouvre quand même : vérifié à part).
- Dans le jeu : `minelib_p2p::tests::the_host_acks_ride_in_its_updates` (sur cette machine,
  128 puis 43 mises à jour par seconde : 63 accusés seuls en 2 s sans la retenue, 0 avec, des
  deux côtés) ; sur le vrai réseau : voir `claude/` dans le projet (la version qui a apporté
  ce changement).

## Quand iroh change de version de noq-proto

`[patch.crates-io]` ne remplace que la version 1.4.0. Si iroh passe à une autre version, il
faut refaire la copie depuis cette version, y remettre chaque changement marqué « (minelib) »,
et changer la version dans `Cargo.toml` (à la racine) et `crates/p2p/Cargo.toml`. Sinon le jeu
réglerait la retenue d'une copie que plus personne n'utilise : l'essai
`minelib_p2p::tests::the_quic_library_is_our_copy` le voit (une seule version de noq-proto,
celle de `vendor/`).
