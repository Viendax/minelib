#!/bin/sh
# (v482) Le jeu pour iPhone et iPad : `minelib_v<N>_ios.ipa`, à partir du programme compilé
# pour `aarch64-apple-ios` (`cargo build --release -p minelib --bin minelib --target
# aarch64-apple-ios`).
#
#   ios/faire-ipa.sh <N> <programme> <dossier de sortie>
#
# L'IPA n'est pas signée : c'est l'outil qui l'installe (iloader, Sideloadly, SideStore,
# AltStore…) qui la signe avec l'identifiant Apple du joueur. Avec un compte Apple gratuit,
# l'appli est à réinstaller (ou rafraîchir) tous les 7 jours. Le dossier de l'appli :
# le programme, sa fiche (ios/Info.plist, numéro posé), ses icônes (ios/AppIcon*.png, faites
# par `python3 assets/logo/icone.py ios --ios`). Sur un Mac, `plutil` vérifie la fiche.
set -eu

n="$1"
exe="$2"
out="$3"
case "$n" in
    '' | *[!0-9]*)
        echo "numéro de version invalide : $n" >&2
        exit 2
        ;;
esac
here="$(cd "$(dirname "$0")" && pwd)"
t="$(mktemp -d)"
trap 'rm -rf "$t"' EXIT

app="$t/Payload/Minelib.app"
mkdir -p "$app"
cp "$exe" "$app/minelib"
chmod 755 "$app/minelib"
sed "s/@VERSION@/$n/g" "$here/Info.plist" > "$app/Info.plist"
if [ "$(uname)" = Darwin ]; then
    plutil -lint "$app/Info.plist"
fi
printf 'APPL????' > "$app/PkgInfo"
cp "$here"/AppIcon*.png "$app/"

mkdir -p "$out"
ipa="$(cd "$out" && pwd)/minelib_v${n}_ios.ipa"
rm -f "$ipa"
(cd "$t" && zip -qr -X "$ipa" Payload)
echo "IPA faite : $ipa"
