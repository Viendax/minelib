//! Sauvegarde des mondes dans `.minelib/saves/<monde>/` :
//!
//! - `level.txt`   : nom, graine, dates, joueur, horloge, inventaire (texte lisible) ;
//! - `edits.bin`   : blocs modifiés par le joueur (le reste est régénéré depuis la graine) ;
//! - `torches.txt` : torches posées (sel chimique, instant d'allumage) ;
//! - `chunks.bin`  : chunks importés (monde Minecraft converti), par plages (`MLCH`). Ou,
//!   si le joueur l'a choisi (`compact_files`), en écriture compacte (`minelib_net::compact` :
//!   chaque bloc deviné d'après ses voisins, 13 à 18 fois plus petit) : le fichier d'avant
//!   est alors réécrit la première fois qu'on ouvre son monde. Les deux se lisent toujours.
//!
//! Un dossier qui contient un monde Minecraft (`level.dat` + `region/`) sans `level.txt`
//! est converti au chargement ; la sauvegarde suivante l'écrit au format Minelib à côté
//! des fichiers d'origine, qui ne sont jamais modifiés.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use minelib_assets::parse_kv;
use minelib_world::gen::Generator;
use minelib_world::Torch;
use minelib_world::{BlockId, ChunkPos, World};

use crate::inventory::{Inventory, Item, Stack, SLOTS};
use crate::mcimport;

#[derive(Clone, Debug)]
pub struct WorldMeta {
    pub name: String,
    /// Graine d'un monde d'avant la v330 (elle fait son terrain) ; d'un monde créé depuis, sa
    /// graine publique (météo, éclairs : `minelib_net::graine::public_seed`). (v330) 0 dans
    /// la copie d'un serveur de construction : le relais la donne, elle n'est pas écrite.
    pub seed: u32,
    /// (v330) Graine d'un monde créé depuis la v330 (64 bits, `graine=` dans `level.txt`) ;
    /// absente d'une carte reçue d'un autre joueur.
    pub graine: Option<u64>,
    /// (v330) Clé de terrain d'un monde `procedural2` (`cle=`, en hexadécimal) : gardée pour
    /// ne pas refaire le calcul lent de `graine` à chaque ouverture ; une carte FPS la porte
    /// (pas sa graine). Absente de la copie d'un serveur de construction.
    pub key: Option<u64>,
    pub created: u64,
    pub last_played: u64,
}

impl WorldMeta {
    /// (v330) La graine dans la liste des mondes : celle d'un monde créé depuis la v330, sinon
    /// celle d'un monde d'avant ; « — » pour une carte qui n'a que sa clé de terrain.
    pub fn seed_label(&self) -> String {
        match (self.graine, self.key) {
            (Some(g), _) => g.to_string(),
            (None, Some(_)) => "—".to_string(),
            (None, None) => self.seed.to_string(),
        }
    }

    /// (v330) La graine à montrer (`/seed`, écran F3, liste des mondes) : celle d'un monde
    /// créé depuis la v330, sinon celle d'un monde d'avant ; `None` : pas dans ce monde (une
    /// carte reçue d'un autre joueur).
    pub fn shown_seed(&self, generator: Generator) -> Option<u64> {
        match self.graine {
            Some(g) => Some(g),
            None if generator == Generator::Procedural2 || self.seed == 0 => None,
            None => Some(self.seed as u64),
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorldSummary {
    pub dir: PathBuf,
    pub meta: WorldMeta,
    /// Monde Minecraft pas encore converti.
    pub minecraft: bool,
}

/// État du joueur enregistré.
#[derive(Clone, Copy, Debug)]
pub struct PlayerState {
    /// (v309) Place absolue (dans le monde), en double précision : la partie compte depuis
    /// une origine proche du joueur (`World::origin`), jusqu'à 16,7 millions de blocs et
    /// au-delà, une place enregistrée en f32 n'y vaudrait qu'au bloc près.
    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
}

/// Mode de jeu : survie (cœurs, dégâts de chute, pas de vol), créatif (vol, invulnérable)
/// ou FPS (comme la survie, sans inventaire ni blocs à casser / poser, avec le ping).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GameMode {
    Survival,
    #[default]
    Creative,
    Fps,
    /// Spectateur : vol forcé, on traverse les blocs, aucune interaction.
    Spectator,
}

impl GameMode {
    pub fn key(self) -> &'static str {
        match self {
            GameMode::Survival => "survival",
            GameMode::Creative => "creative",
            GameMode::Fps => "fps",
            GameMode::Spectator => "spectator",
        }
    }

    /// `0`, `1`, `survival`, `creative` (et en français).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "0" | "s" | "survival" | "survie" => Some(GameMode::Survival),
            "1" | "c" | "creative" | "créatif" | "creatif" => Some(GameMode::Creative),
            "2" | "fps" => Some(GameMode::Fps),
            "3" | "sp" | "spectator" | "spectateur" => Some(GameMode::Spectator),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GameMode::Survival => "Survie",
            GameMode::Creative => "Créatif",
            GameMode::Fps => "FPS",
            GameMode::Spectator => "Spectateur",
        }
    }

    /// Cœurs, dégâts, pas de vol sans /fly.
    pub fn mortal(self) -> bool {
        matches!(self, GameMode::Survival | GameMode::Fps)
    }

    /// Inventaire, objet en main, blocs posés : ni en mode FPS ni en spectateur.
    pub fn has_inventory(self) -> bool {
        matches!(self, GameMode::Survival | GameMode::Creative)
    }
}

/// État de jeu du joueur (mode, vol autorisé en survie, santé en demi-cœurs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameState {
    pub mode: GameMode,
    pub can_fly: bool,
    pub health: u8,
    /// (v357) `/god` : invincible en survie (les monstres peuvent vouloir l'attaquer, sans lui
    /// faire de mal). Gardé avec le monde (`god=1`).
    pub god: bool,
}

impl Default for GameState {
    fn default() -> Self {
        Self {
            mode: GameMode::Creative,
            can_fly: false,
            health: MAX_HEALTH,
            god: false,
        }
    }
}

/// 20 demi-cœurs = 10 cœurs.
pub const MAX_HEALTH: u8 = 20;

pub struct SaveData {
    pub game: GameState,
    pub meta: WorldMeta,
    pub generator: Generator,
    pub player: Option<PlayerState>,
    pub clock: f64,
    /// Heure du jour (0..24) et cycle arrêté.
    pub time: f32,
    pub time_fixed: bool,
    /// (v216) Météo (`Weather::save`) ; vide : monde d'avant la météo.
    pub weather: String,
    /// (v241) La Foudre de Zeus de la carte (`zeus::Legend::save`) : prise ou non, ses
    /// charges ; vide : carte d'avant.
    pub zeus: String,
    pub inventory: Option<Inventory>,
    /// (v223) Point d'apparition choisi par `/setspawn` (sinon : là où l'on a ouvert le
    /// monde). (v309) Place absolue, en double précision.
    pub spawn: Option<[f64; 3]>,
    /// (v309) Origine (en blocs, x et z) depuis laquelle sont comptées les places des objets
    /// au sol de `objets.bin` (des f32 : comptées depuis une origine proche, elles restent
    /// précises loin du centre). (0, 0) : places absolues, comme avant.
    pub objects_origin: [i32; 2],
    /// (v309) Tours de la carte bouclée faits par le joueur (`laps`) : sur x (vers l'est en
    /// plus), sur z (vers le sud en plus) ; `player.pos` est sa place sur la carte. Écrits en
    /// texte (« tours=x,z ») : des entiers de 128 bits, exacts.
    pub laps: [i128; 2],
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Graine à partir du texte saisi : nombre tel quel, sinon hachage du texte, vide = aléatoire.
/// (v330) Sur 64 bits (`minelib_net::graine::parse`).
pub fn parse_seed(text: &str) -> u64 {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    minelib_net::graine::parse(text, n ^ u64::from(std::process::id()).rotate_left(32))
}

/// Date « jj/mm/aaaa hh:mm » (UTC) depuis un horodatage Unix.
pub fn format_date(ts: u64) -> String {
    let days = (ts / 86400) as i64;
    let secs = ts % 86400;
    // Conversion jours → date civile (algorithme de H. Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{d:02}/{m:02}/{y} {:02}:{:02}",
        secs / 3600,
        (secs / 60) % 60
    )
}

/// (v495) Les mondes Minecraft gardés en zip dans le dossier des mondes (tels qu'on les
/// télécharge) : chacun est décompressé une fois dans un dossier du nom de l'archive (sans
/// « .zip »), puis vu comme un monde Minecraft ordinaire (converti à son ouverture, en solo
/// comme en serveur). « On n'a même pas besoin de dézipper une map Minecraft pour que ça
/// fonctionne » (Viendax). L'archive reste où elle est ; un dossier de ce nom déjà là : rien
/// n'est fait. Une archive qui n'est pas un monde Minecraft n'est relue que si elle change.
pub fn unpack_minecraft_zips(saves: &Path) {
    use std::collections::HashSet;
    use std::sync::Mutex;
    static SEEN: Mutex<Option<HashSet<(PathBuf, u64, u64)>>> = Mutex::new(None);
    let Ok(entries) = fs::read_dir(saves) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let is_zip = path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("zip"));
        let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        if !is_zip || !path.is_file() || stem.trim().is_empty() {
            continue;
        }
        let dest = saves.join(stem.trim());
        if dest.exists() {
            continue;
        }
        let meta = e.metadata().ok();
        let key = (
            path.clone(),
            meta.as_ref().map_or(0, |m| m.len()),
            meta.and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs()),
        );
        let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
        if seen.get_or_insert_with(HashSet::new).contains(&key) {
            continue;
        }
        let Some(root) = minelib_assets::minecraft_zip_root(&path) else {
            seen.get_or_insert_with(HashSet::new).insert(key);
            continue;
        };
        match minelib_assets::extract_minecraft_zip(&path, &root, &dest) {
            Ok(()) => log::info!(
                "monde Minecraft « {} » décompressé dans « {} »",
                path.display(),
                dest.display()
            ),
            Err(err) => {
                log::warn!(
                    "monde Minecraft « {} » pas décompressé : {err:#}",
                    path.display()
                );
                seen.get_or_insert_with(HashSet::new).insert(key);
            }
        }
    }
}

pub fn list_worlds(saves: &Path) -> Vec<WorldSummary> {
    unpack_minecraft_zips(saves);
    let mut out: Vec<WorldSummary> = fs::read_dir(saves)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            if let Ok(text) = fs::read_to_string(e.path().join("level.txt")) {
                return Some(WorldSummary {
                    dir: e.path(),
                    meta: parse_meta(&text, &e.file_name().to_string_lossy()),
                    minecraft: false,
                });
            }
            if mcimport::is_minecraft_world(&e.path()) {
                let lvl = mcimport::read_level(&e.path()).ok();
                let meta = WorldMeta {
                    name: lvl.as_ref().map_or_else(
                        || e.file_name().to_string_lossy().to_string(),
                        |l| l.name.clone(),
                    ),
                    seed: lvl.as_ref().map_or(0, |l| l.seed as u32),
                    graine: None,
                    key: None,
                    created: 0,
                    last_played: lvl.as_ref().map_or(0, |l| l.last_played_s),
                };
                return Some(WorldSummary {
                    dir: e.path(),
                    meta,
                    minecraft: true,
                });
            }
            None
        })
        .collect();
    out.sort_by_key(|w| std::cmp::Reverse(w.meta.last_played));
    out
}

fn parse_meta(text: &str, fallback: &str) -> WorldMeta {
    let kv = parse_kv(text);
    let num = |k: &str| kv.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    WorldMeta {
        name: kv
            .get("name")
            .cloned()
            .unwrap_or_else(|| fallback.to_owned()),
        seed: kv.get("seed").and_then(|v| v.parse().ok()).unwrap_or(0),
        graine: kv.get("graine").and_then(|v| v.parse().ok()),
        key: kv
            .get("cle")
            .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
            .filter(|k| *k != 0),
        created: num("created"),
        last_played: num("last_played"),
    }
}

/// Crée le dossier d'un nouveau monde (nom de dossier dérivé du nom, rendu unique).
/// (v330) Un monde créé depuis la v330 a une graine de 64 bits (`graine`) : son terrain vient
/// de sa clé (`minelib_net::graine::terrain_key`, calculée ici une fois et gardée), sa météo
/// de sa graine publique.
pub fn create_world(saves: &Path, name: &str, graine: u64) -> Result<PathBuf> {
    let key = minelib_net::graine::terrain_key(graine);
    create_world_as(
        saves,
        name,
        WorldSeeds {
            seed: minelib_net::graine::public_seed(key),
            graine: Some(graine),
            key: Some(key),
        },
        Generator::Procedural2,
    )
}

/// (v330) Graine d'un monde à créer (voir `WorldMeta`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldSeeds {
    pub seed: u32,
    pub graine: Option<u64>,
    pub key: Option<u64>,
}

/// (v330) Crée un monde avec ces graines et ce générateur (une copie : celle de « Télécharger
/// la carte », d'un monde d'avant la v330 ou non).
pub fn create_world_as(
    saves: &Path,
    name: &str,
    seeds: WorldSeeds,
    generator: Generator,
) -> Result<PathBuf> {
    let base: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_owned();
    let base = if base.is_empty() {
        "monde".to_owned()
    } else {
        base
    };
    let mut dir = saves.join(&base);
    let mut n = 2;
    while dir.exists() {
        dir = saves.join(format!("{base}_{n}"));
        n += 1;
    }
    fs::create_dir_all(&dir).with_context(|| format!("création de {}", dir.display()))?;
    let t = now();
    let meta = WorldMeta {
        name: name.trim().to_owned(),
        seed: seeds.seed,
        graine: seeds.graine,
        key: seeds.key,
        created: t,
        last_played: t,
    };
    write_level(
        &dir,
        &SaveData {
            game: GameState::default(),
            meta,
            generator,
            player: None,
            clock: 0.0,
            time: crate::daytime::START_HOUR,
            time_fixed: false,
            weather: String::new(),
            zeus: String::new(),
            inventory: None,
            spawn: None,
            objects_origin: [0, 0],
            laps: [0, 0],
        },
    )?;
    Ok(dir)
}

fn item_code(item: Item) -> String {
    match item {
        Item::Block(b) => format!("block;{}", b.0),
        Item::Wand => "wand;-".into(),
        Item::Flashlight => "flashlight;-".into(),
        Item::Mic => "micro;-".into(),
        Item::Zeus => "zeus;-".into(),
        Item::Egg => "egg;-".into(),
        Item::Bucket(None) => "bucket;-".into(),
        Item::Bucket(Some(f)) => format!("bucket;{}", f.key()),
        // (Normal : comme avant les tailles.)
        Item::Screen(1) => "screen;-".into(),
        Item::Screen(n) => format!("screen;{n}"),
        Item::Torch(None) => "torch;-".into(),
        Item::Torch(Some(i)) => format!("torch;{i}"),
        Item::Head(n) => format!("head;{}", crate::heads::skin_of(n).field()),
        // (v498) La scie et sa forme ; les débris, par la clé de leur bloc (les numéros des
        // blocs ne bougent pas, mais la clé se lit mieux).
        Item::Saw(cut) => format!("saw;{cut}"),
        Item::Debris(b) => format!("debris;{}", b.def().key),
    }
}

fn parse_item(kind: &str, arg: &str) -> Option<Item> {
    match kind {
        "block" => Some(Item::Block(BlockId(arg.parse().ok()?))),
        "torch" => Some(Item::Torch(arg.parse().ok())),
        "wand" => Some(Item::Wand),
        "flashlight" => Some(Item::Flashlight),
        "micro" => Some(Item::Mic),
        "zeus" => Some(Item::Zeus),
        "egg" => Some(Item::Egg),
        "bucket" => Some(Item::Bucket(match arg {
            "water" => Some(minelib_world::registry::Fluid::Water),
            "lava" => Some(minelib_world::registry::Fluid::Lava),
            _ => None,
        })),
        "screen" => Some(Item::Screen(
            arg.parse::<u8>().map_or(crate::screen::NORMAL, |n| n.min(3)),
        )),
        "head" => Some(Item::Head(crate::heads::intern(
            &crate::heads::HeadSkin::parse(arg)?,
        ))),
        "saw" => crate::saw::Cut::from_index(arg.parse().ok()?).map(|c| Item::Saw(c.index())),
        "debris" => {
            let b = minelib_world::registry::registry().by_key(arg)?;
            (crate::saw::material(b) == Some(b)).then_some(Item::Debris(b))
        }
        _ => None,
    }
}

fn write_level(dir: &Path, d: &SaveData) -> Result<()> {
    let mut s = String::new();
    s += &format!(
        "name={}\nseed={}\ncreated={}\nlast_played={}\n",
        d.meta.name, d.meta.seed, d.meta.created, d.meta.last_played
    );
    // (v330) La graine d'un monde créé depuis la v330, et sa clé de terrain.
    if let Some(g) = d.meta.graine {
        s += &format!("graine={g}\n");
    }
    if let Some(k) = d.meta.key {
        s += &format!("cle={k:016x}\n");
    }
    s += &format!(
        "clock={}\nheure={}\nheure_fixe={}\ngenerator={}\n",
        d.clock,
        d.time,
        d.time_fixed as u8,
        d.generator.name()
    );
    if !d.weather.is_empty() {
        s += &format!("meteo={}\n", d.weather);
    }
    if !d.zeus.is_empty() {
        s += &format!("foudre={}\n", d.zeus);
    }
    s += &format!(
        "gamemode={}\nfly={}\nhealth={}\n",
        d.game.mode.key(),
        d.game.can_fly as u8,
        d.game.health
    );
    if d.game.god {
        s += "god=1\n";
    }
    if let Some(p) = d.player {
        s += &format!(
            "player={},{},{},{},{},{}\n",
            p.pos[0], p.pos[1], p.pos[2], p.yaw, p.pitch, p.flying as u8
        );
    }
    if let Some(p) = d.spawn {
        s += &format!("spawn={},{},{}\n", p[0], p[1], p[2]);
    }
    if d.objects_origin != [0, 0] {
        s += &format!("objets_origine={},{}\n", d.objects_origin[0], d.objects_origin[1]);
    }
    if d.laps != [0, 0] {
        s += &format!("tours={},{}\n", d.laps[0], d.laps[1]);
    }
    if let Some(inv) = &d.inventory {
        s += &format!("selected={}\n", inv.selected);
        for (i, slot) in inv.slots.iter().enumerate() {
            if let Some(st) = slot {
                s += &format!("slot{i}={};{}\n", item_code(st.item), st.count);
            }
        }
    }
    // Monde Minecraft converti : version du convertisseur (une plus récente reconvertit).
    if mcimport::is_minecraft_world(dir) {
        s += &format!("import={}\n", mcimport::IMPORT_VERSION);
    }
    fs::write(dir.join("level.txt"), s)?;
    Ok(())
}

/// Enregistre tout le monde (méta, joueur, inventaire, modifications, torches).
pub fn save_world(dir: &Path, d: &SaveData, world: &World) -> Result<()> {
    write_level(dir, d)?;
    let mut bin = Vec::new();
    let edits: Vec<_> = world.edits().collect();
    bin.extend_from_slice(&(edits.len() as u32).to_le_bytes());
    for (c, i, b) in edits {
        bin.extend_from_slice(&c.x.to_le_bytes());
        bin.extend_from_slice(&c.z.to_le_bytes());
        bin.extend_from_slice(&i.to_le_bytes());
        bin.extend_from_slice(&b.0.to_le_bytes());
    }
    fs::write(dir.join("edits.bin"), bin)?;
    write_chunks_bin(dir, world)?;
    write_carpets(dir, world)?;
    write_machines(dir, world)?;
    write_torches(dir, world)
}

/// (v283) Fichier des piles de tapis de plusieurs couleurs d'un monde.
pub const CARPETS_FILE: &str = "tapis.txt";

/// (v283) Ligne d'une pile de tapis : `x,y,z,sorte sorte …` (du dessous au dessus, noms de
/// `registry::CARPET_KINDS`).
pub fn carpet_line(p: [i32; 3], layers: &[u8]) -> String {
    let kinds: Vec<&str> = layers
        .iter()
        .filter_map(|&k| minelib_world::registry::CARPET_KINDS.get(k as usize).copied())
        .collect();
    format!("{},{},{},{}", p[0], p[1], p[2], kinds.join(" "))
}

/// (v283) Lit une ligne de `carpet_line`.
pub fn parse_carpet(line: &str) -> Option<([i32; 3], Vec<u8>)> {
    let v: Vec<&str> = line.trim().splitn(4, ',').collect();
    let [x, y, z, kinds] = v.as_slice() else {
        return None;
    };
    let layers: Option<Vec<u8>> = kinds
        .split_whitespace()
        .map(minelib_world::registry::carpet_kind)
        .collect();
    Some(([x.parse().ok()?, y.parse().ok()?, z.parse().ok()?], layers?))
}

/// (v283) `tapis.txt` : les piles de tapis de plusieurs couleurs (fichier supprimé s'il n'y
/// en a plus).
fn write_carpets(dir: &Path, world: &World) -> Result<()> {
    let mut lines: Vec<String> = world.carpets().map(|(p, l)| carpet_line(p, l)).collect();
    let path = dir.join(CARPETS_FILE);
    if lines.is_empty() {
        if path.exists() {
            fs::remove_file(&path)?;
        }
        return Ok(());
    }
    lines.sort();
    fs::write(path, lines.join("\n") + "\n")?;
    Ok(())
}

/// (v401) Fichier des réglages des machines de soirée d'un monde (la lumière des lyres réglée
/// sur leur page).
pub const MACHINES_FILE: &str = "machines.txt";

/// (v401) Ligne des réglages d'une machine : `x,y,z,texte` (le texte de
/// `machines::LyreLight`, sur une ligne). `None` : un texte qui ne tient pas sur une ligne.
pub fn machine_line(p: [i32; 3], data: &[u8]) -> Option<String> {
    let t = std::str::from_utf8(data).ok()?;
    let ok = !t.is_empty() && data.len() <= minelib_world::MACHINE_DATA_MAX && !t.contains(['\n', '\r']);
    ok.then(|| format!("{},{},{},{t}", p[0], p[1], p[2]))
}

/// (v401) Lit une ligne de `machine_line`.
pub fn parse_machine(line: &str) -> Option<([i32; 3], Vec<u8>)> {
    let v: Vec<&str> = line.trim_end_matches(['\n', '\r']).splitn(4, ',').collect();
    let [x, y, z, t] = v.as_slice() else {
        return None;
    };
    if t.is_empty() || t.len() > minelib_world::MACHINE_DATA_MAX {
        return None;
    }
    let p = [x.trim().parse().ok()?, y.trim().parse().ok()?, z.trim().parse().ok()?];
    Some((p, t.as_bytes().to_vec()))
}

/// (v401) `machines.txt` : les réglages des machines (fichier supprimé s'il n'y en a plus).
fn write_machines(dir: &Path, world: &World) -> Result<()> {
    let mut lines: Vec<String> = world.machine_data_all().filter_map(|(p, d)| machine_line(p, d)).collect();
    let path = dir.join(MACHINES_FILE);
    if lines.is_empty() {
        if path.exists() {
            fs::remove_file(&path)?;
        }
        return Ok(());
    }
    lines.sort();
    fs::write(path, lines.join("\n") + "\n")?;
    Ok(())
}

/// (v209) `chunks.bin` déjà sur le disque pour cet ensemble de chunks importés (dossier →
/// `World::bases_version`) : ils ne changent jamais après l'import, la sauvegarde ne les
/// réécrit plus à chaque fois (30 à 60 Mo pour une carte, sur le fil du jeu : la partie
/// FPS en enregistrait cinq d'affilée en démarrant).
static BASES_ON_DISK: std::sync::Mutex<Option<HashMap<std::path::PathBuf, u64>>> =
    std::sync::Mutex::new(None);

fn bases_on_disk(dir: &Path, world: &World) -> bool {
    let known = BASES_ON_DISK
        .lock()
        .ok()
        .and_then(|m| m.as_ref().and_then(|m| m.get(dir).copied()));
    known == Some(world.bases_version()) && dir.join("chunks.bin").exists()
}

fn note_bases_on_disk(dir: &Path, world: &World) {
    if let Ok(mut m) = BASES_ON_DISK.lock() {
        m.get_or_insert_with(HashMap::new)
            .insert(dir.to_path_buf(), world.bases_version());
    }
}

/// Plages au-delà desquelles `chunks.bin` reste à l'ancien format : lire l'écriture
/// compacte prend du temps (0,05 à 0,1 seconde par Mo de plages), à chaque ouverture du
/// monde. Une carte de partie FPS fait 0,4 à 2,5 Mo ; un monde Minecraft entier, bien plus
/// gros, garde son fichier d'avant, qui se lit d'un coup.
const COMPACT_FILE_MAX: usize = 16 << 20;

/// (Essais) `chunks.bin` en écriture compacte, sans le fichier du joueur.
#[cfg(test)]
pub(crate) static COMPACT_FILES_IN_TESTS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// `chunks.bin` est-il gardé en écriture compacte ? Seulement si le joueur l'a choisi : un
/// fichier vide `chunks_compacts` dans le dossier du jeu (`.minelib`). Pas par défaut : un
/// jeu d'une version d'avant ne sait pas lire l'écriture compacte, et verrait vides les
/// cartes importées qu'un jeu à jour a réécrites. Sans ce fichier, un `chunks.bin` compact
/// est réécrit à l'ancien format à l'ouverture de son monde : le choix se défait.
pub(crate) fn compact_files() -> bool {
    #[cfg(test)]
    if COMPACT_FILES_IN_TESTS.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| minelib_assets::data_dir().join("chunks_compacts").exists())
}

/// Octets de `chunks.bin` pour ces chunks (x, z, plages) : en écriture compacte si
/// `compact` ; à l'ancien format (`MLCH`) sinon, au-delà de `COMPACT_FILE_MAX`, ou si
/// l'écriture compacte ne les rendait pas à l'identique (jamais vu).
pub(crate) fn chunks_file_as(chunks: &[(i32, i32, Vec<u8>)], compact: bool) -> Vec<u8> {
    let total: usize = chunks.iter().map(|c| c.2.len()).sum();
    if compact && total <= COMPACT_FILE_MAX {
        if let Some(packed) = minelib_net::compact::pack_chunks(chunks) {
            return packed;
        }
    }
    let mut bin = b"MLCH".to_vec();
    bin.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    for (x, z, data) in chunks {
        bin.extend_from_slice(&x.to_le_bytes());
        bin.extend_from_slice(&z.to_le_bytes());
        bin.extend_from_slice(&(data.len() as u32).to_le_bytes());
        bin.extend_from_slice(data);
    }
    bin
}

/// Octets de `chunks.bin` pour ces chunks, au format choisi par le joueur (`compact_files`).
pub(crate) fn chunks_file(chunks: &[(i32, i32, Vec<u8>)]) -> Vec<u8> {
    chunks_file_as(chunks, compact_files())
}

/// Chunks d'un `chunks.bin` (x, z, plages), dans l'ordre du fichier : écriture compacte, ou
/// ancien format. Aucun si le fichier est d'un autre format ou abîmé.
pub(crate) fn read_chunks_file(bin: &[u8]) -> Vec<(i32, i32, Vec<u8>)> {
    if bin.starts_with(minelib_net::compact::CHUNKS_PACKED) {
        // (Un fichier de ce PC : pas de taille à borner, sa somme de contrôle le vérifie.)
        return minelib_net::compact::unpack_chunks(bin, u64::MAX).unwrap_or_else(|| {
            log::error!("chunks.bin illisible (fichier abîmé) : chunks importés ignorés");
            Vec::new()
        });
    }
    let mut out = Vec::new();
    if bin.get(..4) != Some(b"MLCH") {
        return out;
    }
    let mut o = 8;
    while let Some(h) = bin.get(o..o + 12) {
        let x = i32::from_le_bytes(h[0..4].try_into().unwrap());
        let z = i32::from_le_bytes(h[4..8].try_into().unwrap());
        let n = u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize;
        let Some(data) = bin.get(o + 12..o + 12 + n) else {
            break;
        };
        out.push((x, z, data.to_vec()));
        o += 12 + n;
    }
    out
}

/// Écrit `chunks.bin` (fichier temporaire à soi puis renommage : jamais de fichier à moitié
/// écrit, même si deux programmes le font en même temps).
fn write_chunks_bytes(dir: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = dir.join(format!(
        "chunks.bin.{}-{:x}.tmp",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::write(&tmp, bytes)?;
    if let Err(e) = fs::rename(&tmp, dir.join("chunks.bin")) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// Triés : le même fichier pour les mêmes chunks, et des voisins qui se suivent.
fn sorted_chunks(mut chunks: Vec<(i32, i32, Vec<u8>)>) -> Vec<(i32, i32, Vec<u8>)> {
    chunks.sort_by_key(|c| (c.0, c.1));
    chunks
}

/// Le `chunks.bin` du monde `dir` (ses octets `bin`, ses chunks) est-il au format voulu
/// (`compact`) ? Sinon il est réécrit, avec les mêmes chunks : en compact quand le joueur
/// vient de le choisir, à l'ancien format quand il ne le veut plus. Vrai s'il a été réécrit.
pub(crate) fn settle_chunks_file(
    dir: &Path,
    bin: &[u8],
    chunks: &[(i32, i32, Vec<u8>)],
    compact: bool,
) -> bool {
    let is_compact = bin.starts_with(minelib_net::compact::CHUNKS_PACKED);
    let total: usize = chunks.iter().map(|c| c.2.len()).sum();
    if chunks.is_empty() || is_compact == (compact && total <= COMPACT_FILE_MAX) {
        return false;
    }
    let new = chunks_file_as(&sorted_chunks(chunks.to_vec()), compact);
    if new.starts_with(minelib_net::compact::CHUNKS_PACKED) == is_compact {
        return false;
    }
    match write_chunks_bytes(dir, &new) {
        Ok(()) => {
            log::info!(
                "chunks.bin réécrit {} : {} octets au lieu de {}",
                if is_compact {
                    "à l'ancien format"
                } else {
                    "en compact"
                },
                new.len(),
                bin.len()
            );
            true
        }
        Err(e) => {
            log::info!("chunks.bin gardé tel quel : {e}");
            false
        }
    }
}

/// `chunks.bin` : chunks importés (monde Minecraft converti).
fn write_chunks_bin(dir: &Path, world: &World) -> Result<()> {
    if world.base_count() > 0 && !bases_on_disk(dir, world) {
        let chunks = world
            .bases()
            .map(|(c, data)| (c.x, c.z, data.to_vec()))
            .collect();
        write_chunks_bytes(dir, &chunks_file(&sorted_chunks(chunks)))?;
        note_bases_on_disk(dir, world);
    }
    Ok(())
}

/// `torches.txt` : torches posées.
fn write_torches(dir: &Path, world: &World) -> Result<()> {
    let mut f = fs::File::create(dir.join("torches.txt"))?;
    // (v309) À leur place absolue.
    for (p, t) in world.torches_abs() {
        let chem = t.chemical.map_or(-1, |c| c as i32);
        let inf = if t.infinite { ",inf" } else { "" };
        writeln!(f, "{},{},{},{},{}{inf}", p[0], p[1], p[2], chem, t.lit_at)?;
    }
    log::info!("monde enregistré : {}", dir.display());
    Ok(())
}

/// Charge un monde : renvoie les données et un `World` avec ses modifications et torches.
pub fn load_world(dir: &Path) -> Result<(SaveData, World)> {
    if !dir.join("level.txt").exists() && mcimport::is_minecraft_world(dir) {
        return import_minecraft(dir);
    }
    let text = fs::read_to_string(dir.join("level.txt"))
        .with_context(|| format!("{}/level.txt", dir.display()))?;
    let kv = parse_kv(&text);
    let meta = parse_meta(
        &text,
        &dir.file_name().unwrap_or_default().to_string_lossy(),
    );
    let player = kv.get("player").and_then(|v| {
        let f: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (f.len() >= 6 && f[..3].iter().all(|v| v.is_finite())).then(|| PlayerState {
            pos: [f[0], f[1], f[2]],
            yaw: f[3] as f32,
            pitch: f[4] as f32,
            flying: f[5] != 0.0,
        })
    });
    let inventory = kv.contains_key("selected").then(|| {
        let mut inv = Inventory::empty();
        inv.selected = kv
            .get("selected")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            .min(9);
        for i in 0..SLOTS {
            let Some(v) = kv.get(&format!("slot{i}")) else {
                continue;
            };
            let parts: Vec<&str> = v.split(';').collect();
            if parts.len() == 3 {
                if let (Some(item), Ok(count)) = (parse_item(parts[0], parts[1]), parts[2].parse())
                {
                    inv.slots[i] = Some(Stack { item, count });
                }
            }
        }
        inv
    });
    let mut data = SaveData {
        game: GameState {
            mode: kv
                .get("gamemode")
                .and_then(|v| GameMode::parse(v))
                .unwrap_or_default(),
            can_fly: kv.get("fly").is_some_and(|v| v == "1"),
            health: kv
                .get("health")
                .and_then(|v| v.parse().ok())
                .unwrap_or(MAX_HEALTH)
                .min(MAX_HEALTH),
            god: kv.get("god").is_some_and(|v| v == "1"),
        },
        generator: kv
            .get("generator")
            .map_or(Generator::Procedural, |g| Generator::parse(g)),
        clock: kv.get("clock").and_then(|v| v.parse().ok()).unwrap_or(0.0),
        // Anciens mondes : « night=1 » devient minuit.
        time: kv.get("heure").and_then(|v| v.parse().ok()).unwrap_or(
            if kv.get("night").is_some_and(|v| *v == "1") {
                0.0
            } else {
                crate::daytime::START_HOUR
            },
        ),
        time_fixed: kv.get("heure_fixe").is_some_and(|v| *v == "1"),
        weather: kv.get("meteo").map(|v| v.to_string()).unwrap_or_default(),
        zeus: kv.get("foudre").map(|v| v.to_string()).unwrap_or_default(),
        meta,
        player,
        inventory,
        spawn: kv.get("spawn").and_then(|v| {
            let c: Vec<f64> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            match c[..] {
                [x, y, z] if x.is_finite() && y.is_finite() && z.is_finite() => Some([x, y, z]),
                _ => None,
            }
        }),
        objects_origin: kv
            .get("objets_origine")
            .and_then(|v| {
                let c: Vec<i32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                (c.len() == 2).then(|| [c[0], c[1]])
            })
            .unwrap_or([0, 0]),
        // (v309) Deux entiers de 128 bits ; illisibles (trop longs, abîmés) : aucun tour.
        laps: kv
            .get("tours")
            .and_then(|v| {
                let c: Vec<i128> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
                (c.len() == 2).then(|| [c[0], c[1]])
            })
            .unwrap_or([0, 0]),
    };

    let mut world = World::new(data.meta.seed);
    world.generator = data.generator;
    // (v330) Un monde créé depuis la v330 : le terrain de sa clé (gardée, sinon tirée de sa
    // graine). Sans l'une ni l'autre (la copie d'un serveur de construction), la partie la
    // reçoit du relais (`SessionConfig::terrain`).
    if data.generator == Generator::Procedural2 {
        if let Some(k) = data
            .meta
            .key
            .or_else(|| data.meta.graine.map(minelib_net::graine::terrain_key))
        {
            world.terrain = minelib_world::gen::Terrain::v2(k);
            // (Gardée avec le monde à son prochain enregistrement : pas recalculée.)
            data.meta.key = Some(k);
        }
    }
    world.clock = data.clock;
    if let Ok(bin) = fs::read(dir.join("edits.bin")) {
        let n = bin
            .get(..4)
            .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
        for k in 0..n {
            let o = 4 + k * 14;
            let Some(e) = bin.get(o..o + 14) else { break };
            let x = i32::from_le_bytes(e[0..4].try_into().unwrap());
            let z = i32::from_le_bytes(e[4..8].try_into().unwrap());
            let i = u32::from_le_bytes(e[8..12].try_into().unwrap());
            let b = u16::from_le_bytes(e[12..14].try_into().unwrap());
            world.load_edit(ChunkPos { x, z }, i, BlockId(b));
        }
    }
    // Monde Minecraft converti par un convertisseur plus ancien : on le reconvertit (les
    // modifications faites ensuite restent par-dessus).
    let old_import = mcimport::is_minecraft_world(dir)
        && kv
            .get("import")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(1)
            < mcimport::IMPORT_VERSION;
    let reimported = old_import
        && match mcimport::import_world(dir) {
            Ok(imp) => {
                mcimport::write_heads(dir, &imp.heads);
                world.set_bases(imp.chunks);
                let _ = write_chunks_bin(dir, &world);
                if let Ok(mut f) = fs::OpenOptions::new()
                    .append(true)
                    .open(dir.join("level.txt"))
                {
                    let _ = writeln!(f, "import={}", mcimport::IMPORT_VERSION);
                }
                log::info!(
                    "monde Minecraft reconverti (convertisseur {})",
                    mcimport::IMPORT_VERSION
                );
                true
            }
            Err(e) => {
                log::warn!("reconversion du monde Minecraft : {e:#}");
                false
            }
        };
    if !reimported {
        if let Ok(bin) = fs::read(dir.join("chunks.bin")) {
            let chunks = read_chunks_file(&bin);
            // Pas au format que veut le joueur (`compact_files`) : réécrit, une fois.
            settle_chunks_file(dir, &bin, &chunks, compact_files());
            world.set_bases(
                chunks
                    .into_iter()
                    .map(|(x, z, data)| (ChunkPos { x, z }, data))
                    .collect(),
            );
            // (v209) Ce qui est sur le disque : pas à réécrire.
            note_bases_on_disk(dir, &world);
        }
    }
    if let Ok(text) = fs::read_to_string(dir.join("torches.txt")) {
        for line in text.lines() {
            let v: Vec<&str> = line.split(',').collect();
            if !(5..=6).contains(&v.len()) {
                continue;
            }
            let (Ok(x), Ok(y), Ok(z), Ok(c), Ok(t)) = (
                v[0].parse(),
                v[1].parse(),
                v[2].parse(),
                v[3].parse::<i32>(),
                v[4].parse(),
            ) else {
                continue;
            };
            world.load_torch(
                [x, y, z],
                Torch {
                    chemical: (c >= 0).then_some(c as usize),
                    lit_at: t,
                    infinite: v.get(5).is_some_and(|s| s.trim() == "inf"),
                },
            );
        }
    }
    // (v283) Les piles de tapis de plusieurs couleurs.
    if let Ok(text) = fs::read_to_string(dir.join(CARPETS_FILE)) {
        for (p, layers) in text.lines().filter_map(parse_carpet) {
            world.load_carpet(p, layers);
        }
    }
    // (v401) Les réglages des machines (la lumière des lyres).
    if let Ok(text) = fs::read_to_string(dir.join(MACHINES_FILE)) {
        for (p, data) in text.lines().filter_map(parse_machine) {
            world.load_machine_data(p, data);
        }
    }
    Ok((data, world))
}

/// (v495) Convertit pour de bon un monde Minecraft pas encore converti (`WorldSummary::minecraft`) :
/// ses fichiers de Minelib sont écrits à côté des originaux (gardés tels quels), comme à sa
/// première ouverture en solo. Pour l'ouvrir en serveur directement : « je dois pouvoir
/// directement lancer ma map Minecraft en serveur […] elle est convertie par le jeu puis lancée
/// en serveur comme n'importe quelle autre map du jeu » (Viendax). Déjà converti : rien.
pub fn convert_minecraft(dir: &Path) -> Result<()> {
    if dir.join("level.txt").exists() || !mcimport::is_minecraft_world(dir) {
        return Ok(());
    }
    let (data, world) = import_minecraft(dir)?;
    save_world(dir, &data, &world)?;
    log::info!("monde Minecraft converti : {}", dir.display());
    Ok(())
}

/// Convertit un monde Minecraft (lecture seule) en monde Minelib en mémoire.
fn import_minecraft(dir: &Path) -> Result<(SaveData, World)> {
    let imp = mcimport::import_world(dir)?;
    mcimport::write_heads(dir, &imp.heads);
    let seed = imp.level.seed as u32;
    let mut world = World::new(seed);
    // Autour de la carte : plat pour un monde « superflat », vide sinon.
    world.generator = if imp.level.generator.contains("flat") {
        Generator::Flat
    } else {
        Generator::Void
    };
    world.set_bases(imp.chunks);
    for t in &imp.torches {
        world.load_torch(
            *t,
            Torch {
                chemical: None,
                lit_at: 0.0,
                infinite: false,
            },
        );
    }
    let off = imp.y_offset as f32;
    let player = match imp
        .level
        .player
        .filter(|(p, _)| p.iter().any(|v| *v != 0.0))
    {
        Some((p, rot)) => PlayerState {
            pos: [p[0], p[1] + off as f64, p[2]],
            // Minecraft : lacet 0 = sud (+Z), tangage positif = vers le bas.
            yaw: rot[0].to_radians() + std::f32::consts::PI,
            pitch: -rot[1].to_radians(),
            flying: false,
        },
        None => {
            let [sx, _, sz] = imp.level.spawn;
            world.ensure_chunk(ChunkPos::containing(sx, sz));
            let y = world
                .top_solid(sx, sz)
                .map_or(imp.level.spawn[1] + imp.y_offset, |t| t + 1);
            PlayerState {
                pos: [sx as f64 + 0.5, y as f64, sz as f64 + 0.5],
                yaw: 0.0,
                pitch: 0.0,
                flying: false,
            }
        }
    };
    let t = now();
    let data = SaveData {
        game: GameState::default(),
        generator: world.generator,
        meta: WorldMeta {
            name: imp.level.name.clone(),
            seed,
            graine: None,
            key: None,
            created: t,
            last_played: imp.level.last_played_s,
        },
        player: Some(player),
        clock: 0.0,
        time: crate::daytime::START_HOUR,
        time_fixed: false,
        weather: String::new(),
        zeus: String::new(),
        inventory: None,
        spawn: None,
        objects_origin: [0, 0],
        laps: [0, 0],
    };
    Ok((data, world))
}

#[cfg(test)]
mod tests {
    #[test]
    fn spectator_mode_parses_and_has_no_inventory() {
        for k in ["3", "sp", "spectator", "spectateur"] {
            assert_eq!(GameMode::parse(k), Some(GameMode::Spectator));
        }
        assert!(!GameMode::Spectator.has_inventory() && !GameMode::Spectator.mortal());
        assert_eq!(
            GameMode::parse(GameMode::Spectator.key()),
            Some(GameMode::Spectator)
        );
    }

    use super::*;

    #[test]
    fn create_save_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("minelib-saves-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w1 = create_world(&dir, "Mon monde !", 42).unwrap();
        let w2 = create_world(&dir, "Mon monde !", 7).unwrap();
        assert_ne!(w1, w2);
        assert_eq!(list_worlds(&dir).len(), 2);

        let (mut data, mut world) = load_world(&w1).unwrap();
        // (v330) Un monde neuf : graine de 64 bits, terrain de sa clé, graine publique tirée
        // de la clé (météo).
        let key = minelib_net::graine::terrain_key(42);
        assert_eq!(data.meta.graine, Some(42));
        assert_eq!(data.meta.key, Some(key));
        assert_eq!(data.meta.seed, minelib_net::graine::public_seed(key));
        assert_eq!(data.generator, Generator::Procedural2);
        assert_eq!(world.terrain, minelib_world::gen::Terrain::v2(key));
        assert_eq!(data.meta.shown_seed(data.generator), Some(42));
        assert_eq!(data.meta.name, "Mon monde !");
        world.ensure_chunk(ChunkPos { x: 0, z: 0 });
        world.set(3, 150, 4, BlockId::PLANKS);
        world.place_torch(5, 150, 5, Some(2));
        world.place_torch(6, 150, 5, Some(1));
        world.set_torch_infinite([6, 150, 5]);
        // (v283) Une pile de tapis rouge, blanc, mousse.
        let stack = minelib_world::registry::Layers::Carpet { n: 3, kind: 16 }
            .block()
            .unwrap();
        world.set(7, 150, 2, stack);
        world.set_carpet_layers([7, 150, 2], &[14, 0, 16]);
        // (v401) Une lyre réglée sur sa page.
        let lyre = minelib_world::registry::registry().by_key("lyre").unwrap();
        world.set(8, 150, 2, lyre);
        let settings = br#"{"i":9.0,"a":24.0}"#;
        world.set_machine_data([8, 150, 2], settings);
        world.clock = 99.5;
        data.clock = world.clock;
        data.player = Some(PlayerState {
            pos: [1.5, 80.0, -3.0],
            yaw: 1.0,
            pitch: -0.2,
            flying: true,
        });
        let mut inv = Inventory::starter();
        inv.selected = 4;
        data.inventory = Some(inv);
        save_world(&w1, &data, &world).unwrap();

        let (d2, mut w) = load_world(&w1).unwrap();
        assert_eq!((d2.meta.graine, d2.meta.key), (Some(42), Some(key)));
        assert_eq!(w.terrain, world.terrain);
        w.ensure_chunk(ChunkPos { x: 0, z: 0 });
        assert_eq!(w.get(3, 150, 4), BlockId::PLANKS);
        assert_eq!(w.get(5, 150, 5), BlockId::TORCH);
        assert_eq!(w.torch([5, 150, 5]).unwrap().chemical, Some(2));
        assert!(!w.torch([5, 150, 5]).unwrap().infinite);
        assert!(w.torch([6, 150, 5]).unwrap().infinite);
        assert_eq!(w.carpet_layers([7, 150, 2]), Some(vec![14, 0, 16]));
        assert_eq!(
            fs::read_to_string(w1.join(CARPETS_FILE)).unwrap(),
            "7,150,2,red white moss\n"
        );
        assert_eq!(parse_carpet("1,2,3,red red"), Some(([1, 2, 3], vec![14, 14])));
        assert_eq!(parse_carpet("1,2,3,rouge"), None);
        // (v401) Les réglages de la lyre : relus pour sa case.
        assert_eq!(w.machine_data([8, 150, 2]), Some(&settings[..]));
        assert_eq!(
            fs::read_to_string(w1.join(MACHINES_FILE)).unwrap(),
            "8,150,2,{\"i\":9.0,\"a\":24.0}\n"
        );
        assert_eq!(parse_machine("1,-2,3,{\"i\":1}"), Some(([1, -2, 3], b"{\"i\":1}".to_vec())));
        assert_eq!(parse_machine("1,2,3,"), None);
        assert_eq!(machine_line([1, 2, 3], b"a\nb"), None);
        assert_eq!(d2.clock, 99.5);
        assert!(d2.player.unwrap().flying);
        let inv = d2.inventory.unwrap();
        assert_eq!(inv.selected, 4);
        assert_eq!(inv.slots, Inventory::starter().slots);
        let _ = fs::remove_dir_all(&dir);
    }

    /// (v309) « Aucun problème jusqu'à 16,7 millions » : loin du centre du monde, la partie
    /// compte depuis une origine proche du joueur ; ce qui est enregistré reste à sa place
    /// absolue, au millième de bloc près : le joueur, le point d'apparition, les blocs, les
    /// torches, l'origine des objets au sol. Relu depuis une autre origine (ou depuis le
    /// centre), tout est au même endroit.
    #[test]
    fn far_away_everything_is_saved_at_its_exact_place() {
        let dir = std::env::temp_dir().join(format!("minelib-loin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w1 = create_world(&dir, "Très loin", 42).unwrap();
        let (mut data, mut world) = load_world(&w1).unwrap();
        // La partie compte depuis 16 777 216 / 0 (4 096 × 4 096 blocs, 1 048 576 chunks).
        let far = ChunkPos {
            x: 16_777_216 / 16,
            z: 0,
        };
        world.set_origin(far);
        world.ensure_chunk(ChunkPos { x: 0, z: 0 });
        world.set(3, 150, 4, BlockId::PLANKS);
        world.place_torch(5, 150, 5, Some(2));
        data.player = Some(PlayerState {
            pos: [16_777_216.0 + 1.537, 80.25, -3.125],
            yaw: 1.0,
            pitch: -0.2,
            flying: true,
        });
        data.spawn = Some([16_777_219.5, 81.0, 7.75]);
        data.objects_origin = [16_777_216, 0];
        save_world(&w1, &data, &world).unwrap();

        let (d2, mut w) = load_world(&w1).unwrap();
        let p = d2.player.unwrap().pos;
        assert_eq!(p, [16_777_216.0 + 1.537, 80.25, -3.125], "au millième près");
        assert!((p[0] - 16_777_217.537).abs() < 1e-6);
        assert_eq!(d2.spawn, Some([16_777_219.5, 81.0, 7.75]));
        assert_eq!(d2.objects_origin, [16_777_216, 0]);
        // Relu depuis le centre du monde : le bloc et la torche à leur place absolue.
        let c = ChunkPos::containing(16_777_219, 4);
        w.ensure_chunk(c);
        assert_eq!(w.get(16_777_219, 150, 4), BlockId::PLANKS);
        assert_eq!(w.get(3, 150, 4), BlockId::AIR, "pas au centre du monde");
        assert_eq!(w.torch([16_777_221, 150, 5]).unwrap().chemical, Some(2));
        // Et depuis une autre origine (8 192 blocs plus loin) : à leur place, comptée depuis
        // elle.
        let (_, mut w3) = load_world(&w1).unwrap();
        w3.set_origin(ChunkPos {
            x: (16_777_216 + 8_192) / 16,
            z: 0,
        });
        w3.ensure_chunk(ChunkPos::containing(3 - 8_192, 4));
        assert_eq!(w3.get(3 - 8_192, 150, 4), BlockId::PLANKS);
        let _ = fs::remove_dir_all(&dir);
    }

    /// (v309) La carte bouclée : les tours du joueur enregistrés exactement (entiers de 128
    /// bits), et un bloc posé juste au-delà de la limite (la partie comptant depuis une origine
    /// de ce côté-ci) relu à sa place depuis une origine de l'autre côté.
    #[test]
    fn laps_and_blocks_across_the_edge_of_the_map_are_kept() {
        use minelib_world::lap::{HALF, LAP_CHUNKS};
        let dir = std::env::temp_dir().join(format!("minelib-tour-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w1 = create_world(&dir, "Le tour", 42).unwrap();
        let (mut data, mut world) = load_world(&w1).unwrap();
        // L'origine 4 096 blocs avant la limite, à l'est.
        let east = ChunkPos {
            x: ((HALF - 4_096) / 16) as i32,
            z: 0,
        };
        world.set_origin(east);
        // 4 100 blocs plus loin : de l'autre côté (−HALF + 4).
        let local = ChunkPos::containing(4_100, 7);
        assert_eq!(world.abs_chunk(local).x as i64, -(LAP_CHUNKS / 2));
        world.ensure_chunk(local);
        world.set(4_100, 150, 7, BlockId::PLANKS);
        assert_eq!(world.abs_block([4_100, 150, 7]), [-(HALF as i32) + 4, 150, 7]);
        data.laps = [i128::MAX / 7, -3];
        save_world(&w1, &data, &world).unwrap();

        let (d2, _) = load_world(&w1).unwrap();
        assert_eq!(d2.laps, [i128::MAX / 7, -3]);
        // Depuis une origine de l'autre côté (4 096 blocs après la limite) : le bloc est là, à
        // 4 092 blocs avant elle.
        let (_, mut w) = load_world(&w1).unwrap();
        w.set_origin(ChunkPos {
            x: ((-HALF + 4_096) / 16) as i32,
            z: 0,
        });
        let back = ChunkPos::containing(-4_092, 7);
        w.ensure_chunk(back);
        assert_eq!(w.get(-4_092, 150, 7), BlockId::PLANKS);
        assert_eq!(w.local_block([-(HALF as i32) + 4, 150, 7]), [-4_092, 150, 7]);
        // Et depuis l'origine d'avant, toujours de l'autre côté de la limite.
        let (_, mut w) = load_world(&w1).unwrap();
        w.set_origin(east);
        w.ensure_chunk(local);
        assert_eq!(w.get(4_100, 150, 7), BlockId::PLANKS);
        // Un monde d'avant (sans tours) : aucun.
        let w2 = create_world(&dir, "Sans tour", 1).unwrap();
        assert_eq!(load_world(&w2).unwrap().0.laps, [0, 0]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn minecraft_world_is_imported_then_saved_our_way() {
        use crate::mcimport::tests::{compound, modern_chunk, region, root};
        use crate::mcimport::Nbt;
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("minelib-mc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let w = dir.join("MonMondeMC");
        fs::create_dir_all(w.join("region")).unwrap();
        fs::write(
            w.join("region/r.0.0.mca"),
            region(&[modern_chunk(0, 0), modern_chunk(1, 0)]),
        )
        .unwrap();
        let level = compound(vec![(
            "Data",
            compound(vec![
                ("LevelName", Nbt::String("Château".into())),
                ("DataVersion", Nbt::Int(3700)),
                ("LastPlayed", Nbt::Long(1_700_000_000_000)),
                ("WorldGenSettings", compound(vec![("seed", Nbt::Long(-42))])),
                (
                    "Player",
                    compound(vec![
                        (
                            "Pos",
                            Nbt::List(vec![Nbt::Double(5.5), Nbt::Double(65.0), Nbt::Double(6.5)]),
                        ),
                        (
                            "Rotation",
                            Nbt::List(vec![Nbt::Float(90.0), Nbt::Float(10.0)]),
                        ),
                    ]),
                ),
            ]),
        )]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&root(&level)).unwrap();
        fs::write(w.join("level.dat"), gz.finish().unwrap()).unwrap();

        let list = list_worlds(&dir);
        assert_eq!(list.len(), 1);
        assert!(list[0].minecraft);
        assert_eq!(list[0].meta.name, "Château");

        let (data, mut world) = load_world(&w).unwrap();
        assert_eq!(data.meta.seed, (-42i64) as u32);
        let p = data.player.unwrap();
        assert_eq!(p.pos, [5.5, 129.0, 6.5]);
        world.ensure_chunk(ChunkPos { x: 1, z: 0 });
        assert_eq!(world.get(20, 128, 3), BlockId::GRASS);
        assert_eq!(world.get(19, 129, 4), BlockId::TORCH);
        assert!(world.torch([19, 129, 4]).is_some());
        // Hors de la zone importée : vide (le monde n'est pas « superflat »).
        assert_eq!(world.generator, Generator::Void);
        world.ensure_chunk(ChunkPos { x: 9, z: 9 });
        assert_eq!(world.get(150, 0, 150), BlockId::AIR);
        world.set(20, 140, 3, BlockId::BRICK);
        save_world(&w, &data, &world).unwrap();

        // Rechargé au format Minelib (level.txt), fichiers Minecraft intacts.
        assert!(
            w.join("level.txt").exists()
                && w.join("chunks.bin").exists()
                && w.join("level.dat").exists()
        );
        let list = list_worlds(&dir);
        assert!(!list[0].minecraft);
        let (_, mut again) = load_world(&w).unwrap();
        again.ensure_chunk(ChunkPos { x: 1, z: 0 });
        assert_eq!(again.get(20, 128, 3), BlockId::GRASS);
        assert_eq!(again.get(20, 140, 3), BlockId::BRICK);
        assert_eq!(again.base_count(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dates_and_seeds() {
        assert_eq!(format_date(0), "01/01/1970 00:00");
        assert_eq!(format_date(1_794_130_000), "08/11/2026 09:26");
        assert_eq!(parse_seed("12345"), 12345);
        assert_eq!(parse_seed("bonjour"), parse_seed("bonjour"));
        assert_ne!(parse_seed("bonjour"), parse_seed("salut"));
    }
}
