# wgpu-hal 25.0.2, retouché pour Minelib (v420)

Copie de `wgpu-hal` 25.0.2 (crates.io, licence MIT ou Apache-2.0, fichiers `LICENSE.MIT` et
`LICENSE.APACHE` ici ; sans ses exemples), utilisée à la place de l'original par
`[patch.crates-io]` dans le `Cargo.toml` du dépôt. Les changements ne touchent que DirectX 12
(`src/dx12`) ; chacun est marqué « (minelib) » dans le code.

## Pourquoi

Viendax, 29 novembre 2026 : « raccourcir l'attente elle-même, en passant au compilateur plus
récent de Microsoft (DXC) ou en gardant les shaders compilés d'un lancement à l'autre. Fais les
deux ». wgpu 25 ne garde rien sous DirectX 12 : chaque pipeline traduit ses shaders en HLSL
(naga) puis les compile, à chaque lancement, et autant de fois qu'un même point d'entrée sert à
des pipelines différents. Avec FXC, chez Viendax : 25 s avant d'ouvrir la fenêtre, plus 70 à
100 s de compilations en tâche de fond.

## Ce qui change

- **Cache disque** (`crates/shadercache`, `minelib-shadercache`) :
  - `src/dx12/mod.rs` : `CompiledShader::Cached(Vec<u8>)` (du code lu dans le cache), et
    `CompiledShader::bytes` (le code compilé, pour l'y ranger).
  - `src/dx12/device.rs`, `load_shader` : avant de compiler, la clé de la compilation
    (`minelib_shadercache::key` : la version de wgpu-hal, le compilateur, `dxc` ou `fxc`, sa
    version donnée par le jeu, les réglages debug et f16, la source HLSL écrite par naga, le
    point d'entrée, la cible) ; le code gardé pour elle s'il y en a, sinon la compilation, puis
    son code rangé.
  - Sans `minelib_shadercache::configure` (appelé par le jeu), rien ne change. Un fichier abîmé
    est ignoré (empreinte BLAKE3 vérifiée) : le shader est recompilé.
- **DXC sur plusieurs fils** (`src/dx12/shader_compilation.rs`) : les interfaces de DXC ne se
  partagent pas entre fils, et wgpu-hal 25 en gardait un seul exemplaire pour tout le device ;
  le jeu crée ses pipelines sur plusieurs fils à la fois. Chaque compilation crée maintenant son
  compilateur et son validateur (`DxcContainer::tools`), relâchés à la fin.
- **Nom des shaders pour DXC** (`src/dx12/shader_compilation.rs`, v422) : l'étiquette du
  shader, donnée à DXC comme nom de sa source, réduite à des lettres, chiffres et `_` suivis de
  `.hlsl` : DXC 1.9 refusait de lire la source sous un nom avec des espaces, des deux-points ou
  des accents (« error reading 'ciel : nuages' », v420).
- **Refus de DXC notés** (`src/dx12/device.rs`) : un shader refusé par DXC, ou un pipeline
  refusé par le pilote (`E_INVALIDARG`) quand son code vient de DXC, est noté par
  `minelib_shadercache::note_failure` (fichier `echec_dxc.txt` du cache) : le jeu repasse à FXC
  aux lancements suivants de la même version.
- `Cargo.toml` : la dépendance `minelib-shadercache` (chemin `../../crates/shadercache`) ; les
  exemples et les dépendances de développement retirés.

## Mettre wgpu à jour

Reprendre la nouvelle version de `wgpu-hal` dans ce dossier et refaire les changements
ci-dessus (chercher « minelib » dans `src/dx12`). Sans ce dossier ni la ligne
`[patch.crates-io]`, le jeu marche sans le cache, mais DXC n'y supporte plus plusieurs fils :
il faut alors repasser à FXC (`minelib_render::set_dxc` jamais appelé).
