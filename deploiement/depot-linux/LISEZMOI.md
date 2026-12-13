# Le dépôt Minelib sur une machine Linux, pour n'importe qui

(v508) Deux versions pour Linux, bien distinctes :

- **« relais »** (`deploiement/relais-linux`) : pour des machines de confiance. Un relais
  garde des comptes, reçoit les joueurs, porte leurs parties.
- **« dépôt »** (ce dossier) : pour **n'importe qui**, sans rien régler. Il garde des objets du
  jeu pour les relais, et rien d'autre. Pas plus de confiance qu'un joueur.

## Ce qu'il fait

Les relais posent les mondes publics (et ce qui va avec) chez plusieurs gardiens (trois
copies ; cinq pour la liste des mondes publics et les cartes certifiées) : des relais Nostr
publics, et des dépôts comme celui-ci. Ce qu'il garde est **scellé** (illisible pour
lui), **signé** (il ne peut pas le changer sans que ça se voie) et a une **date de fin**. Un
relais qui lit compare toujours avec les autres gardiens. Un même monde n'est jamais chez deux
dépôts : les autres copies sont toujours chez des gardiens du dehors.

Il refuse tout ce qui n'est pas un objet du jeu (autre genre, autre forme d'adresse, sans
date de fin, trop gros, mal signé). Plein, il refuse aussi : les relais en prennent un autre.

## Ce que personne ne voit

Il se joint par **iroh**, par les serveurs relais d'iroh seulement, de nœud anonyme à nœud
anonyme : ni l'adresse IP de la machine du dépôt ni celle des relais qui s'y connectent n'est
visible de l'autre bout. **Aucun port à ouvrir.** Les serveurs relais d'iroh voient l'adresse
de la machine (comme celle de tout joueur), et GitHub quand il se met à jour. Pour qu'ils ne
voient qu'une adresse de Cloudflare : faire sortir la machine par Cloudflare WARP.

Une façade WebSocket peut s'ajouter, derrière Cloudflare : voir `deploiement/depot-cloudflare`.

## Installer

```sh
curl -fsSL https://raw.githubusercontent.com/Viendax/minelib/main/deploiement/depot-linux/installer.sh | sudo sh
```

Il faut une machine x86_64 avec systemd, une distribution assez récente (bibliothèque C 2.35
ou plus : Debian 12, Ubuntu 22.04 et plus récentes) et un accès root. Il met en place :

- le compte système `minelib-depot` (sans connexion possible) ;
- le programme dans `/opt/minelib-depot`, les données dans `/var/lib/minelib-depot` ;
- le service `minelib-depot`, qui n'écrit que dans son dossier ;
- la minuterie `minelib-depot-maj` : toutes les dix minutes, la dernière version publiée sur
  GitHub (empreinte vérifiée, essayée sur la machine), comme le relais.

Avant que GitHub ait une version avec le dépôt : `sudo sh installer.sh
minelib-relay_vNN_linux-x86_64` (le programme, et son `.sha256` à côté s'il y est).

## Régler

Un seul fichier, à la racine de son dossier : `/var/lib/minelib-depot/depot.txt`, écrit au
premier lancement.

```
place = 5
# facade = 127.0.0.1:27660
```

- `place` : la place qu'il prend, en Go (5 par défaut). Une version remplacée, effacée ou
  finie rend sa place.
- `facade` : une façade WebSocket sur cette adresse (voir `deploiement/depot-cloudflare`).

Puis `sudo systemctl restart minelib-depot`.

## Garder ses objets dans une base MySQL (facultatif)

(v523) Par défaut, il garde chaque objet dans un fichier de son dossier (`objets/`). Sur une
machine qui ne veut pas de données dans des fichiers, il les garde dans une base **MySQL**
(8.0 et plus) **ou MariaDB** : une base et un utilisateur pour lui seul, qui a tous les droits
sur cette base et aucun ailleurs. Il y crée sa table (`objets`) au premier lancement.

```
sudo systemctl edit minelib-depot
```

et, entre les deux lignes de commentaire :

```
[Service]
Environment=MINELIB_DEPOT_BASE=mysql://utilisateur:mot-de-passe@127.0.0.1:3306/base
```

Le mot de passe en lettres et chiffres seulement (sinon, l'écrire comme dans une adresse web :
`%40` pour `@`…). Puis `sudo systemctl restart minelib-depot`. Au démarrage, **il reprend dans la
base les fichiers qu'il gardait, puis les efface** ; rien n'est perdu. Sans réponse de la base,
il l'attend deux minutes, puis s'arrête (et systemd le relance) : jamais de fichiers à sa
place. Un refus de la base (mot de passe, droits) l'arrête aussitôt, avec la raison dans
`journalctl -u minelib-depot` (jamais l'adresse ni le mot de passe).

Vérifier le réglage sans rien lancer d'autre : `sudo -u minelib-depot env
MINELIB_DEPOT_BASE=… /opt/minelib-depot/minelib-relay --depot --verifier --dir
/var/lib/minelib-depot` (il ouvre la base comme au démarrage, y reprend les fichiers, dit ce
qu'il garde et s'arrête).

Pour revenir aux fichiers : retirer la ligne ; il repart vide (ce que garde la base y reste ;
les relais reposent leurs objets d'eux-mêmes, chez lui ou ailleurs).

## Le faire connaître

Au lancement, il écrit la ligne qui le nomme : `journalctl -u minelib-depot | grep depots.txt`
→ `iroh:<nœud> <nom> [pays]` (son adresse est aussi dans `noeud.txt`, dans son dossier). Elle va dans `depots.txt`, à la racine du dépôt du jeu (une
version du jeu la porte ensuite à tous les relais). Son identité est dans
`noeud_depot.key` : à garder (sans elle, il change de nœud), à ne donner à personne.

## Ses limites

Par nœud qui s'y connecte : poses, lectures, octets posés et lus par heure ; et pour toute la
machine, les octets posés et lus. Au-delà, il refuse sans rien perdre. Il ne distingue pas les
objets d'un vrai monde de ceux qu'on y mettrait pour le remplir (comme tout gardien public) :
plein, il refuse, et les relais vont ailleurs.
