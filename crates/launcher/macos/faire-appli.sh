#!/bin/sh
# (v463) L'appli « Minelib Launcher » pour Mac, et son zip (`Minelib-Launcher-macOS.zip`,
# toujours le même nom : le lien « dernière version » ne change jamais).
#
#   crates/launcher/macos/faire-appli.sh <version> <sortie> <lanceur-aarch64> [lanceur-x86_64]
#
# Avec les deux exécutables, l'appli marche sur les Mac à puce Apple et sur les Mac Intel
# (`lipo`). Elle est signée « ad hoc » (sans compte développeur Apple) : la première
# ouverture se valide une fois dans Réglages Système → Confidentialité et sécurité →
# « Ouvrir quand même ». Ce qu'elle télécharge ensuite (le jeu) n'est pas mis en quarantaine.
# Lancé depuis la racine du dépôt (l'icône est `assets/logo/minelib.icns`). Sur un Mac pour
# `lipo`, `codesign` et `ditto` ; ailleurs (essais), une seule architecture et `zip`.
set -eu

version="$1"
out="$2"
arm="$3"
intel="${4:-}"
here="$(cd "$(dirname "$0")" && pwd)"
app="$out/Minelib Launcher.app"

rm -rf "$app" "$out/Minelib-Launcher-macOS.zip"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if [ -n "$intel" ] && [ -f "$intel" ] && command -v lipo >/dev/null 2>&1; then
    lipo -create -output "$app/Contents/MacOS/minelib-launcher" "$arm" "$intel"
else
    cp "$arm" "$app/Contents/MacOS/minelib-launcher"
fi
chmod 755 "$app/Contents/MacOS/minelib-launcher"
sed "s/@VERSION@/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"
cp "$here/../../../assets/logo/minelib.icns" "$app/Contents/Resources/minelib.icns"
printf 'APPL????' > "$app/Contents/PkgInfo"

if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$app"
    codesign --verify --deep --strict "$app"
fi
if command -v ditto >/dev/null 2>&1; then
    (cd "$out" && ditto -c -k --keepParent "Minelib Launcher.app" Minelib-Launcher-macOS.zip)
else
    (cd "$out" && zip -qry Minelib-Launcher-macOS.zip "Minelib Launcher.app")
fi
echo "appli faite : $out/Minelib-Launcher-macOS.zip"
