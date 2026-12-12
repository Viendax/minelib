#!/usr/bin/env bash
# (v477) Les deux APK de Minelib pour Android, à partir du jeu compilé (libminelib.so) :
#   - minelib_v<N>_android.apk : le jeu (io.github.viendax.minelib, versionCode N) ;
#   - Minelib-Launcher-Android.apk : le lanceur (io.github.viendax.minelib.launcher), qui
#     installe et met à jour le jeu depuis les Releases GitHub (android/lanceur).
# Chacun avec son empreinte (.sha256), le jeu compressé (.gz), et le numéro du lanceur
# (Minelib-Launcher-Android.version, son versionCode). Rien d'autre n'est téléchargé : pas de
# Gradle, seulement les outils du SDK Android.
#
# Usage : android/faire-apk.sh <N> <libminelib.so> <dossier de sortie> <clé.pk8> [certificat]
#   libminelib.so : `cargo rustc --release --target aarch64-linux-android -p minelib --lib
#                   --crate-type cdylib`, avec `-C link-arg=-Wl,-z,max-page-size=16384`
#                   (pages de 16 Ko, exigées par Android 15 et plus) ;
#   clé.pk8       : la clé de signature (DER, PKCS#8 ou PKCS#1 RSA) ;
#   certificat    : le sien, par défaut android/signature/certificat.pem. Son empreinte est
#                   inscrite dans l'Android Developer Console : un APK signé par une autre clé
#                   est refusé ici.
# Outils (variables d'environnement) :
#   ANDROID_HOME (ou ANDROID_SDK_ROOT) avec platforms/android-36 et des build-tools 35 ou plus,
#   ou bien ANDROID_JAR et BUILD_TOOLS ; NDK seulement si le jeu demande libc++_shared.so ;
#   javac (JDK 17 ou plus), zip, unzip, readelf (ou celui du NDK), sha256sum, openssl.
#   ABI : (v489) le processeur du jeu compilé, `arm64-v8a` par défaut (les téléphones) ;
#   `x86_64` pour l'émulateur Android d'un PC (`--target x86_64-linux-android`). Un APK fait
#   pour l'émulateur ne se publie pas : la publication ne fait que celui des téléphones.
set -euo pipefail

if [ $# -lt 4 ]; then
  echo "usage : $0 <N> <libminelib.so> <dossier de sortie> <clé.pk8> [certificat]" >&2
  exit 2
fi
n=$1
so=$2
sortie=$3
cle=$4
ici=$(cd "$(dirname "$0")" && pwd)
cert=${5:-$ici/signature/certificat.pem}
case "$n" in
  '' | *[!0-9]*) echo "numéro de version invalide : $n" >&2; exit 2 ;;
esac
abi=${ABI:-arm64-v8a}
case "$abi" in
  arm64-v8a) triple=aarch64-linux-android ;;
  x86_64) triple=x86_64-linux-android ;;
  *) echo "ABI inconnue : $abi (arm64-v8a ou x86_64)" >&2; exit 2 ;;
esac

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
jar=${ANDROID_JAR:-$sdk/platforms/android-36/android.jar}
bt=${BUILD_TOOLS:-}
if [ -z "$bt" ]; then
  bt=$(ls -d "$sdk"/build-tools/* 2>/dev/null | sort -V | tail -1)
fi
for f in "$jar" "$bt/aapt2" "$bt/d8" "$bt/zipalign" "$bt/apksigner" "$bt/core-lambda-stubs.jar" \
  "$so" "$cle" "$cert" "$ici/verificateur/rustls-platform-verifier-0.2.0.aar"; do
  if [ ! -e "$f" ]; then
    echo "introuvable : $f" >&2
    exit 1
  fi
done
readelf=readelf
if [ -n "${NDK:-}" ] && [ -x "$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf" ]; then
  readelf=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-readelf
fi

t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

# --- Le jeu compilé ------------------------------------------------------------------------
# NativeActivity appelle ANativeActivity_onCreate (android-activity), qui démarre android_main
# (crates/app/src/mobile.rs).
# (grep -c lit tout : avec pipefail, grep -q qui s'arrête au premier trouvé ferait échouer
# readelf, coupé en pleine écriture.)
if [ "$("$readelf" --dyn-syms -W "$so" | grep -c ' ANativeActivity_onCreate$')" = 0 ]; then
  echo "$so n'exporte pas ANativeActivity_onCreate" >&2
  exit 1
fi
# (v489) Rien du C++ ne doit rester à trouver ailleurs quand la bibliothèque C++ n'est pas
# demandée (`libc++_shared.so`) : Android refuserait de charger le jeu. De la v477 à la v488,
# `__cxa_pure_virtual` et d'autres manquaient ainsi, et le jeu ne s'ouvrait sur aucun appareil.
if [ "$("$readelf" -d -W "$so" | grep -c 'libc++_shared.so')" = 0 ]; then
  manque=$("$readelf" --dyn-syms -W "$so" | awk '$7 == "UND" { print $8 }' \
    | grep -E '^(__cxa_(pure_virtual|guard_|begin_catch|end_catch|throw|allocate)|__gxx_personality|_Zn[wa]|_Zd[la]|_ZSt|_ZTV)' | sort -u | tr '\n' ' ' || true)
  if [ -n "$manque" ]; then
    echo "$so : la bibliothèque C++ n'y est pas liée en entier, il manque : $manque" >&2
    exit 1
  fi
fi
# Pages de 16 Ko : chaque segment chargé aligné sur 0x4000 au moins.
for a in $("$readelf" -l -W "$so" | awk '$1 == "LOAD" { print $NF }'); do
  if [ $((a)) -lt 16384 ]; then
    echo "$so n'est pas aligné sur des pages de 16 Ko (-Wl,-z,max-page-size=16384)" >&2
    exit 1
  fi
done
mkdir -p "$t/natif/lib/$abi"
cp "$so" "$t/natif/lib/$abi/libminelib.so"
for lib in $("$readelf" -d -W "$so" | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p'); do
  case "$lib" in
    libc.so | libm.so | libdl.so | liblog.so | libandroid.so | libEGL.so | libGLESv1_CM.so | \
      libGLESv2.so | libGLESv3.so | libvulkan.so | libaaudio.so | libOpenSLES.so | \
      libnativewindow.so | libmediandk.so | libz.so | libjnigraphics.so | libsync.so | \
      libamidi.so | libcamera2ndk.so | libbinder_ndk.so) ;;
    libc++_shared.so)
      cp "${NDK:?NDK manquant : le jeu demande libc++_shared.so}/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/$triple/libc++_shared.so" \
        "$t/natif/lib/$abi/"
      ;;
    *)
      echo "bibliothèque inattendue demandée par le jeu : $lib" >&2
      exit 1
      ;;
  esac
done

# --- Ressources ----------------------------------------------------------------------------
# Les icônes (assets/logo/icone.py --android), et la règle réseau du vérificateur HTTPS du
# système avec sa partie Java (android/verificateur).
unzip -q "$ici/verificateur/rustls-platform-verifier-0.2.0.aar" \
  classes.jar res/xml/network_security_config.xml -d "$t/aar"
"$bt/aapt2" compile --dir "$ici/res" -o "$t/icones.zip"
mkdir -p "$t/xml"
"$bt/aapt2" compile "$t/aar/res/xml/network_security_config.xml" -o "$t/xml"

# --- Le jeu --------------------------------------------------------------------------------
sed "s/@VERSION@/$n/g" "$ici/jeu/AndroidManifest.xml" > "$t/jeu-manifeste.xml"
"$bt/aapt2" link -o "$t/jeu.apk" -I "$jar" --manifest "$t/jeu-manifeste.xml" \
  "$t/icones.zip" "$t"/xml/*.flat
# (v490) L'activité du jeu (android/jeu/src : plein écran, bords de l'encoche, clavier à
# l'écran), avec la partie Java du vérificateur HTTPS.
mkdir -p "$t/dex-jeu" "$t/classes-jeu"
javac -encoding UTF-8 -source 8 -target 8 -Xlint:-options \
  -bootclasspath "$jar:$bt/core-lambda-stubs.jar" -d "$t/classes-jeu" \
  $(find "$ici/jeu/src" -name '*.java')
"$bt/d8" --release --min-api 26 --lib "$jar" --output "$t/dex-jeu" "$t/aar/classes.jar" \
  $(find "$t/classes-jeu" -name '*.class')
(cd "$t/dex-jeu" && zip -q -X "$t/jeu.apk" classes.dex)
# Bibliothèques rangées sans compression (extractNativeLibs="false") : Android les charge
# directement depuis l'APK, alignées par zipalign.
(cd "$t/natif" && zip -q -X -0 -D -r "$t/jeu.apk" lib)

# --- Le lanceur ----------------------------------------------------------------------------
mkdir -p "$t/classes" "$t/dex-lanceur"
javac -encoding UTF-8 -source 8 -target 8 -Xlint:-options \
  -bootclasspath "$jar:$bt/core-lambda-stubs.jar" -d "$t/classes" \
  $(find "$ici/lanceur/src" -name '*.java')
"$bt/d8" --release --min-api 26 --lib "$jar" --output "$t/dex-lanceur" \
  $(find "$t/classes" -name '*.class')
"$bt/aapt2" link -o "$t/lanceur.apk" -I "$jar" --manifest "$ici/lanceur/AndroidManifest.xml" \
  "$t/icones.zip"
(cd "$t/dex-lanceur" && zip -q -X "$t/lanceur.apk" classes.dex)
lv=$(sed -n 's/.*android:versionCode="\([0-9]*\)".*/\1/p' "$ici/lanceur/AndroidManifest.xml" | sed -n 1p)
if [ -z "$lv" ]; then
  echo "versionCode du lanceur illisible" >&2
  exit 1
fi

# --- Alignement, signature, vérifications --------------------------------------------------
# apksigner ne lit que le PKCS#8 ; `openssl genpkey -outform DER` écrit du PKCS#1 : la clé est
# remise en PKCS#8, le temps de signer, dans le dossier temporaire (lisible par ce seul compte).
(umask 077 && openssl pkcs8 -topk8 -nocrypt -inform DER -in "$cle" -outform DER -out "$t/cle.pk8")
cle=$t/cle.pk8
if grep -q 'BEGIN CERTIFICATE' "$cert"; then forme=PEM; else forme=DER; fi
voulu=$(openssl x509 -in "$cert" -inform "$forme" -outform DER | sha256sum | cut -d' ' -f1)
signer() {
  "$bt/zipalign" -f -P 16 4 "$1" "$t/aligne.apk"
  rm -f "$t/signe.apk"
  "$bt/apksigner" sign --key "$cle" --cert "$cert" --min-sdk-version 26 \
    --alignment-preserved --v4-signing-enabled false --out "$t/signe.apk" "$t/aligne.apk"
  "$bt/zipalign" -c -P 16 4 "$t/signe.apk"
  "$bt/apksigner" verify --min-sdk-version 26 "$t/signe.apk"
  # Toutes les empreintes de signataire que donne apksigner (« Signer #1 certificate SHA-256
  # digest: … » jusqu'aux build-tools 36.1, « V3.0 Signer: certificate SHA-256 digest: … »
  # depuis les 37) : il en faut une seule, celle du certificat.
  local vu
  vu=$("$bt/apksigner" verify --print-certs "$t/signe.apk" \
    | sed -n 's/.*[Cc]ertificate SHA-256 digest: *\([0-9a-fA-F:]*\).*/\1/p' \
    | tr -d ':' | tr 'A-F' 'a-f' | sort -u)
  if [ "$vu" != "$voulu" ]; then
    echo "$2 : pas signé par la seule clé du certificat (${vu:-empreinte illisible}) ; apksigner dit :" >&2
    "$bt/apksigner" verify --print-certs "$t/signe.apk" >&2 || true
    exit 1
  fi
  # Dans le dossier de sortie seulement une fois tout vérifié : un APK raté n'y laisse rien.
  mv "$t/signe.apk" "$2"
}
mkdir -p "$sortie"
jeu=$sortie/minelib_v${n}_android.apk
lanceur=$sortie/Minelib-Launcher-Android.apk
signer "$t/jeu.apk" "$jeu"
signer "$t/lanceur.apk" "$lanceur"
for f in "$jeu" "$lanceur"; do
  sha256sum "$f" | cut -d' ' -f1 > "$f.sha256"
done
# Le jeu compressé (comme le `.zst` de Windows) : environ 40 % de moins à télécharger. Le
# lanceur le décompresse en le recevant et vérifie l'empreinte de l'APK.
gzip -9 -n -c "$jeu" > "$jeu.gz"
echo "$lv" > "$sortie/Minelib-Launcher-Android.version"

"$bt/aapt2" dump badging "$jeu" | sed -n 1p
"$bt/aapt2" dump badging "$lanceur" | sed -n 1p
ls -l "$jeu" "$jeu.gz" "$lanceur"
