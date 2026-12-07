# Clé de signature Android (v477)

`certificat.pem` est le certificat **public** de la clé qui signe les deux applis Android de
Minelib (le jeu `io.github.viendax.minelib` et le lanceur `io.github.viendax.minelib.launcher`).
Il est dans chaque APK publié ; n'importe qui peut le lire.

- Nom : `CN=Minelib`, RSA 4096, valable jusqu'au 6 décembre 2056.
- Empreinte SHA-256 :
  `0A:0D:F7:57:BE:8E:01:F4:94:B3:1E:20:18:28:EC:28:6C:10:3B:E3:8A:0C:9B:FF:76:C2:03:77:AD:45:4E:93`
- Cette empreinte est inscrite pour les deux applis dans l'Android Developer Console de
  Viendax (vérification des développeurs Android, distribution limitée).

La clé **secrète** n'est jamais dans ce dépôt :

- sur le PC de Viendax, `%APPDATA%\.minelib\signature-android\cle.pk8` (avec une copie à garder
  ailleurs : perdue, plus aucune mise à jour ne s'installerait par-dessus les applis
  installées) ;
- dans le secret GitHub `ANDROID_SIGNING_KEY` (la même clé en base64), pour que la publication
  (`.github/workflows/release.yml`, travail `android`) signe les APK.

`android/faire-apk.sh` refuse un APK qui ne serait pas signé par la clé de ce certificat. Le
lanceur, lui, n'installe que des APK signés par la même clé que lui, et Android refuse toute
mise à jour signée par une autre clé.

Pourquoi pas la clé du compte Fox (7 décembre 2026) : Android ne signe pas avec ce type de clé
(Ed25519), elle est scellée au matériel du PC (GitHub ne pourrait pas signer, et un changement
de carte mère la perdrait), et Google relie la clé inscrite au nom légal du compte développeur.
