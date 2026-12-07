# Vérificateur HTTPS du système : sa partie Java (v477)

Sur Android, le jeu vérifie les certificats HTTPS avec le vérificateur du système, comme sur
Windows et Mac (crate `rustls-platform-verifier`, initialisé par `crates/app/src/mobile.rs`).
Sur Android, ce vérificateur a une petite partie en Java, livrée à part par ses auteurs :

- `rustls-platform-verifier-0.2.0.aar`, la version qui va avec `rustls-platform-verifier`
  0.7.1 et `rustls-platform-verifier-android` 0.2.0 (Cargo.lock).
- Pris tel quel dans le dépôt des auteurs, branche `maven-archive`
  (https://github.com/rustls/rustls-platform-verifier, commit
  `1aa691352a5e0c215210dfc9a3c2f2078639dc91`), dossier
  `android-release-support/maven/org/rustls/rustls-platform-verifier/0.2.0/`.
- SHA-1 `28b6b316c2749a7c94b4d19061f12c64759a0e27` (celle publiée à côté par les auteurs),
  SHA-256 `aa021794230fbc2f0be355999e2cf67398dd563de066a2e17001ffbd0b69101b`.
- Licence : MIT ou Apache-2.0, au choix (celle du crate).

`android/faire-apk.sh` en tire :

- `classes.jar` : trois classes (`org.rustls.platformverifier.CertificateVerifier`,
  `StatusCode`, `VerificationResult`), converties en `classes.dex` dans l'APK du jeu ;
- `res/xml/network_security_config.xml` : la règle réseau de l'APK du jeu (manifeste,
  `android:networkSecurityConfig`). Pas de HTTP en clair, sauf vers les listes de révocation
  des autorités de certification (signées, donc sans risque en clair). Aucune autorité ajoutée :
  seules celles du système comptent.

Pour changer de version : prendre l'AAR de la version qui va avec le nouveau crate, au même
endroit, vérifier sa SHA-1 avec celle publiée à côté, et mettre ce fichier à jour.
