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
# (v513) Et l'écran de lancement (ios/Lancement.storyboard, compilé par ibtool d'Xcode, avec
# ses images ios/demarrage@2x.png et @3x.png) : le logo et le rail de la barre au lieu d'un
# écran noir. Sans Xcode (ou si ibtool échoue), l'IPA se fait quand même, avec l'écran de
# lancement d'avant (vide).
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
    # (v513) L'écran de lancement : compilé, il remplace l'écran vide (UILaunchScreen).
    if xcrun --sdk iphoneos ibtool --errors --warnings --output-format human-readable-text \
        --minimum-deployment-target 15.0 --target-device iphone --target-device ipad \
        --compile "$app/Lancement.storyboardc" "$here/Lancement.storyboard" \
        && [ -d "$app/Lancement.storyboardc" ]; then
        cp "$here"/demarrage@2x.png "$here"/demarrage@3x.png "$app/"
        plutil -remove UILaunchScreen "$app/Info.plist"
        plutil -insert UILaunchStoryboardName -string Lancement "$app/Info.plist"
        echo "écran de lancement : Lancement.storyboard compilé"
    else
        rm -rf "$app/Lancement.storyboardc"
        echo "attention : écran de lancement pas compilé (ibtool), l'écran vide d'avant reste" >&2
    fi
    plutil -lint "$app/Info.plist"
fi
printf 'APPL????' > "$app/PkgInfo"
cp "$here"/AppIcon*.png "$app/"

mkdir -p "$out"
ipa="$(cd "$out" && pwd)/minelib_v${n}_ios.ipa"
rm -f "$ipa"
(cd "$t" && zip -qr -X "$ipa" Payload)
echo "IPA faite : $ipa"
