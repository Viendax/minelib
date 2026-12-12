#!/bin/sh
# Minelib (v508) : le « dépôt » Minelib sur une machine Linux (x86_64, systemd), pour
# n'importe qui. Rien à régler, aucun port à ouvrir :
#
#   curl -fsSL https://raw.githubusercontent.com/Viendax/minelib/main/deploiement/depot-linux/installer.sh | sudo sh
#
# ou, le fichier téléchargé : sudo sh installer.sh
#
# Le dépôt garde des objets du jeu pour les relais Minelib, comme un gardien du dehors : des
# objets scellés (illisibles pour lui), signés (il ne peut pas les changer), avec une date de
# fin. Rien d'autre : ni compte, ni mot de passe, ni partie ; pas plus de confiance qu'un joueur.
# On le joint par iroh, par les serveurs relais d'iroh seulement : ni l'adresse IP de cette
# machine ni celle de qui s'y connecte n'est visible de l'autre bout.
#
# Ce qu'il met en place :
# - un compte système `minelib-depot`, sans connexion possible ;
# - le programme dans /opt/minelib-depot, ses données dans /var/lib/minelib-depot ;
# - le service `minelib-depot` (relancé s'il s'arrête, et au démarrage de la machine), qui
#   n'écrit que dans son dossier ;
# - la minuterie `minelib-depot-maj` : toutes les dix minutes, une version plus récente ?
#   Téléchargée depuis la Release de GitHub, empreinte SHA-256 vérifiée, essayée sur cette
#   machine, puis mise en place et le service relancé. Rien à compiler ici.
#
# Sa place : 5 Go, réglable dans /var/lib/minelib-depot/depot.txt (puis
# `systemctl restart minelib-depot`). Relancer ce script ne perd rien.
#
# Avant que GitHub ait une version avec le dépôt : `sudo sh installer.sh <programme>`, avec un
# `minelib-relay_vNN_linux-x86_64` déjà là (et son `.sha256` à côté, vérifié s'il y est).
set -eu

DIR=/opt/minelib-depot
DATA=/var/lib/minelib-depot
# La première version qui a le dépôt.
PREMIERE=508

[ "$(id -u)" = 0 ] || { echo "À lancer en root : sudo sh installer.sh"; exit 1; }
[ "$(uname -m)" = x86_64 ] || { echo "Seulement pour x86_64 (cette machine : $(uname -m))."; exit 1; }
command -v systemctl >/dev/null 2>&1 || { echo "Il faut systemd."; exit 1; }
if ! command -v curl >/dev/null 2>&1; then
    if command -v apt-get >/dev/null 2>&1; then
        apt-get install -y -q curl ca-certificates >/dev/null
    else
        echo "Il faut curl."
        exit 1
    fi
fi

id minelib-depot >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin minelib-depot
mkdir -p "$DIR" "$DATA"
chown minelib-depot:minelib-depot "$DATA"
chmod 700 "$DATA"

# Un programme donné : essayé ici, puis mis en place (s'il est plus récent).
if [ $# -gt 0 ]; then
    f=$1
    n=$(basename "$f" | sed -n 's/^minelib-relay_v\([0-9][0-9]*\)_linux-x86_64$/\1/p')
    [ -n "$n" ] || { echo "$f : il faut un minelib-relay_vNN_linux-x86_64"; exit 2; }
    [ "$n" -ge "$PREMIERE" ] || { echo "v$n : pas encore de dépôt (il faut la v$PREMIERE ou plus)"; exit 2; }
    if [ -f "$f.sha256" ]; then
        [ "$(tr -d ' \r\n' < "$f.sha256")" = "$(sha256sum "$f" | cut -d' ' -f1)" ] || { echo "$f : empreinte fausse"; exit 1; }
    fi
    cp "$f" "$DIR/minelib-relay.new"
    chmod 755 "$DIR/minelib-relay.new"
    set +e
    "$DIR/minelib-relay.new" --essai-de-lancement >/dev/null 2>&1
    rc=$?
    set -e
    if [ "$rc" != 2 ]; then
        rm -f "$DIR/minelib-relay.new"
        echo "v$n : ne démarre pas sur cette machine (code $rc)"
        exit 1
    fi
    if [ "$n" -ge "$(cat "$DIR/version" 2>/dev/null || echo 0)" ]; then
        mv -f "$DIR/minelib-relay.new" "$DIR/minelib-relay"
        echo "$n" > "$DIR/version"
    else
        rm -f "$DIR/minelib-relay.new"
    fi
fi

cat > "$DIR/maj.sh" <<MAJ
#!/bin/sh
# Minelib (v508) : met le dépôt à la dernière version publiée sur GitHub, s'il y en a une plus
# récente (minuterie minelib-depot-maj, toutes les dix minutes).
set -eu
REPO=Viendax/minelib
DIR=$DIR
PREMIERE=$PREMIERE
MAJ
cat >> "$DIR/maj.sh" <<'MAJ'
# La dernière version : la page « latest » renvoie vers …/tag/vNN.
tag=$(curl -fsSI --max-time 30 "https://github.com/$REPO/releases/latest" | tr -d '\r' |
    sed -n 's|^[Ll]ocation: .*/tag/v\([0-9][0-9]*\)$|\1|p' | tail -n 1)
[ -n "$tag" ] || exit 0
[ "$tag" -ge "$PREMIERE" ] || exit 0
cur=$(cat "$DIR/version" 2>/dev/null || echo 0)
[ "$tag" -gt "$cur" ] || exit 0
name="minelib-relay_v${tag}_linux-x86_64"
url="https://github.com/$REPO/releases/download/v$tag/$name"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Pas encore là (la compilation pour Linux suit celle pour Windows) : à la prochaine fois.
curl -fsSL --max-time 900 -o "$tmp/bin" "$url" || exit 0
curl -fsSL --max-time 60 -o "$tmp/sum" "$url.sha256" || exit 0
want=$(tr -d ' \r\n' < "$tmp/sum")
got=$(sha256sum "$tmp/bin" | cut -d' ' -f1)
if [ "$want" != "$got" ]; then
    echo "v$tag : empreinte fausse, rien n'est changé" >&2
    exit 1
fi
chmod 755 "$tmp/bin"
# Démarre-t-il sur cette machine (bibliothèque C assez récente) ? Une option inconnue le fait
# s'arrêter tout de suite, avec le code 2.
set +e
"$tmp/bin" --essai-de-lancement >/dev/null 2>&1
rc=$?
set -e
if [ "$rc" != 2 ]; then
    echo "v$tag : ne démarre pas sur cette machine (code $rc), rien n'est changé" >&2
    exit 1
fi
cp "$tmp/bin" "$DIR/minelib-relay.new"
mv -f "$DIR/minelib-relay.new" "$DIR/minelib-relay"
echo "$tag" > "$DIR/version"
systemctl restart minelib-depot
echo "dépôt Minelib : v$tag"
MAJ
chmod 755 "$DIR/maj.sh"

cat > /etc/systemd/system/minelib-depot.service <<UNIT
[Unit]
Description=Minelib : dépôt
After=network-online.target
Wants=network-online.target
# (Pas encore téléchargé : la minuterie le démarre quand il est là.)
ConditionPathExists=$DIR/minelib-relay

[Service]
User=minelib-depot
WorkingDirectory=$DATA
ExecStart=$DIR/minelib-relay --depot --dir $DATA
Restart=always
RestartSec=5
LimitNOFILE=65536
NoNewPrivileges=true
ProtectHome=true
PrivateTmp=true
ProtectSystem=strict
ReadWritePaths=$DATA

[Install]
WantedBy=multi-user.target
UNIT

cat > /etc/systemd/system/minelib-depot-maj.service <<UNIT
[Unit]
Description=Minelib : mise à jour du dépôt
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
ExecStart=$DIR/maj.sh
UNIT

cat > /etc/systemd/system/minelib-depot-maj.timer <<UNIT
[Unit]
Description=Minelib : mise à jour du dépôt, toutes les dix minutes

[Timer]
OnBootSec=1min
OnUnitActiveSec=10min
RandomizedDelaySec=60

[Install]
WantedBy=timers.target
UNIT

systemctl daemon-reload
systemctl enable -q minelib-depot minelib-depot-maj.timer
systemctl start minelib-depot-maj.timer
"$DIR/maj.sh" || true
if [ -x "$DIR/minelib-relay" ]; then
    systemctl restart minelib-depot
    echo "Dépôt Minelib v$(cat "$DIR/version") en route."
    echo "Sa place : $DATA/depot.txt (5 Go par défaut)."
    echo "Son nœud, pour depots.txt : journalctl -u minelib-depot | grep depots.txt"
else
    echo "Pas encore de version du dépôt pour Linux sur GitHub : la minuterie l'installera dès"
    echo "qu'elle y sera (dans les dix minutes qui suivent sa publication)."
fi
echo "État : systemctl status minelib-depot ; journal : journalctl -u minelib-depot -f"
