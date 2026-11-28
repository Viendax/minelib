//! Lumières placées par le joueur (éditeur de lumières, touche L) : lumières ponctuelles et
//! projecteurs, enregistrées avec chaque monde (`lumieres.json` dans son dossier), réglages
//! généraux (`.minelib/lumieres.txt`), gobos (motifs fournis et images du dossier
//! `.minelib/gobos`) et lumières automatiques sur les blocs lumineux.
//!
//! Version Minelib d'IRLights (mod Minecraft de qualet, licence MIT) : mêmes réglages et
//! mêmes valeurs par défaut (voir `minelib_render::DynLight` pour le rendu).
//!
//! (v224) Les lumières font partie de la carte : elles partent avec elle (paquet signé, voir
//! `fpsmap::package`) et, sur un serveur de construction, les OP les posent pour tout le
//! monde (`lightnet`). Seules les lumières proches, dans des chunks chargés, sont allumées
//! et listées dans l'éditeur (`Lights::loaded`). Elles restent coupées en partie FPS en
//! ligne.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use glam::Vec3;
use minelib_render::{DynKind, DynLight, DynSettings, GoboImage};
use minelib_world::World;
use serde::{Deserialize, Serialize};

/// Fichier des lumières d'un monde (dans son dossier).
pub const SCENE_FILE: &str = "lumieres.json";
/// Réglages généraux (dans `.minelib`).
const SETTINGS_FILE: &str = "lumieres.txt";
/// Date (secondes Unix) de la dernière partie avec des lumières (dans `.minelib`) : leurs
/// shaders sont alors compilés dès le lancement du jeu.
const USED_FILE: &str = "lumieres_utilisees.txt";
/// Au-delà, on ne les prépare plus au lancement.
const USED_FOR_S: u64 = 7 * 24 * 3600;

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Note qu'une partie s'est servie des lumières (voir [`used_recently`]).
pub fn mark_used(root: &Path) {
    if let Err(e) = std::fs::write(root.join(USED_FILE), format!("{}\n", unix_now())) {
        log::warn!("{USED_FILE} : {e}");
    }
}

/// Les lumières ont-elles servi ces sept derniers jours ?
pub fn used_recently(root: &Path) -> bool {
    std::fs::read_to_string(root.join(USED_FILE))
        .ok()
        .and_then(|t| t.trim().parse::<u64>().ok())
        .is_some_and(|t| unix_now().saturating_sub(t) < USED_FOR_S)
}
/// Dossier des images de gobos du joueur (dans `.minelib`).
pub const GOBO_DIR: &str = "gobos";
/// Lumières placées au plus dans un monde. (v224) 1024 (192 avant) : seules les plus
/// proches sont chargées (`LOADED_MAX`, à `LOADED_DIST` blocs au plus).
pub const MAX_PLACED: usize = 1024;
/// (v224) Lumières placées chargées au plus (allumées, listées dans l'éditeur) : les plus
/// proches de la caméra.
pub const LOADED_MAX: usize = 192;
/// (v224) Une lumière est chargée si son chunk l'est et si sa portée arrive à moins de cette
/// distance (blocs) de la caméra (plus loin, ni elle ni ses rayons ne se voient).
pub const LOADED_DIST: f32 = 192.0;

/// (v251) Rayon le plus grand de la boule de lumière (blocs).
pub const BALL_MAX: f32 = 3.0;
/// (v365) Portée la plus longue d'une lumière (blocs), quelle que soit sa sorte (une lumière
/// ponctuelle s'arrêtait à 64).
pub const REACH_MAX: f32 = 128.0;
/// (v365) Faisceau d'une lumière qui éclaire tout autour (degrés) : une lumière ponctuelle.
pub const ANGLE_ALL: f32 = 360.0;
/// (v365) Le plus large faisceau d'un projecteur (degrés) ; au-delà, c'est une lumière
/// ponctuelle.
pub const ANGLE_MAX: f32 = 359.0;
/// (v365) Le plus large faisceau qui porte un gobo (degrés) : un motif se projette devant la
/// lumière, pas derrière elle.
pub const GOBO_MAX_ANGLE: f32 = 179.0;

/// (v251) Boule de lumière d'une lumière ponctuelle, à dessiner (`Lights::balls`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    /// Centre (la lumière).
    pub at: [f32; 3],
    /// Rayon (blocs).
    pub radius: f32,
    /// Couleur (linéaire).
    pub color: [f32; 3],
    /// Force (selon l'intensité).
    pub force: f32,
    /// (v258) Fondu des bords (0 … 1, `PlacedLight::ball_edge`).
    pub edge: f32,
}

/// Sorte de lumière.
///
/// (v365) Une seule lumière, deux réglages de départ. Les deux sortes passent par le même
/// calcul (même fenêtre de portée, même éclairage des surfaces, mêmes ombres, mêmes rayons) ;
/// un projecteur a en plus un faisceau (un angle, un bord doux, un gobo s'il fait moins de
/// 180°), une lumière ponctuelle est le même faisceau ouvert à 360°. L'une devient l'autre
/// (`PlacedLight::set_kind`, `set_beam_angle`) en gardant tout le reste. Le fichier ne change
/// pas (`sorte`, `rayon` pour l'une, `portee` pour l'autre).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    #[serde(rename = "ponctuelle")]
    Point,
    #[serde(rename = "projecteur")]
    Spot,
}

/// Une lumière placée (format du fichier `lumieres.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacedLight {
    /// Identifiant stable pendant la partie (cache des ombres) ; pas enregistré.
    #[serde(skip)]
    pub id: u64,
    /// (v224) Identifiant de la lumière dans la carte, le même chez tous les joueurs d'un
    /// serveur (enregistré ; une lumière d'avant en reçoit un tiré de sa place et de son
    /// contenu, le même partout : voir `load_scene`).
    pub uid: u64,
    #[serde(rename = "nom")]
    pub name: String,
    #[serde(rename = "sorte")]
    pub kind: Kind,
    /// Allumée (une lumière éteinte reste dans la liste).
    #[serde(rename = "allumee")]
    pub on: bool,
    pub position: [f64; 3],
    /// Direction du projecteur (vers le bas par défaut).
    pub direction: [f32; 3],
    /// Couleur (sRGB, 0..1).
    #[serde(rename = "couleur")]
    pub color: [f32; 3],
    #[serde(rename = "intensite")]
    pub intensity: f32,
    /// Portée d'une lumière ponctuelle (blocs).
    #[serde(rename = "rayon")]
    pub radius: f32,
    /// Portée d'un projecteur (blocs).
    #[serde(rename = "portee")]
    pub range: f32,
    /// Angle du faisceau (degrés, angle total) et douceur du bord (degrés).
    pub angle: f32,
    #[serde(rename = "douceur_bord")]
    pub edge: f32,
    /// Rayons volumétriques : allumés, force, densité, directivité (anisotropie).
    #[serde(rename = "rayons")]
    pub volumetric: bool,
    #[serde(rename = "force_rayons")]
    pub beam: f32,
    #[serde(rename = "densite")]
    pub density: f32,
    #[serde(rename = "directivite")]
    pub anisotropy: f32,
    /// (v365) Rayons : de combien ils se concentrent près de la source (0 … 1). 0 : visibles
    /// jusqu'au bout de la portée (ce que fait un projecteur) ; 1 : serrés près de la source
    /// (ce que fait une lumière ponctuelle). `None` : selon sa sorte, comme avant (pas écrit :
    /// les lumières d'avant gardent le même texte, et la carte la même signature).
    #[serde(rename = "rayons_pres_source", skip_serializing_if = "Option::is_none")]
    pub beam_fade: Option<f32>,
    #[serde(rename = "ombres")]
    pub shadows: bool,
    /// Douceur des ombres : taille de la source (blocs), 0 = réglage général.
    #[serde(rename = "douceur_ombres")]
    pub bulb: f32,
    #[serde(rename = "entites_seulement")]
    pub entities_only: bool,
    #[serde(rename = "blocs_seulement")]
    pub blocks_only: bool,
    /// Gobo (projecteur) : nom du motif ("" : aucun), rotation (degrés), échelle, inversé.
    pub gobo: String,
    pub gobo_rotation: f32,
    pub gobo_echelle: f32,
    pub gobo_inverse: bool,
    /// (v251) Lumière ponctuelle : rayon (blocs) d'une boule de lumière à son centre, 0 :
    /// aucune. « Une petite boule de lumière : elle n'éclaire rien, c'est l'illusion d'une
    /// lumière très intense au centre ; le curseur part de 0 et augmente son rayon. »
    /// (Pas écrite sans boule : les lumières d'avant gardent le même texte, et la même
    /// signature de la carte.)
    #[serde(rename = "boule", skip_serializing_if = "no_ball")]
    pub ball: f32,
    /// (v258) Fondu des bords de la boule de lumière (0 … 1) : « un curseur pour l'opacité de
    /// ses bords, qui réduit l'opacité et la taille qu'elle prend, et que ce soit
    /// progressif ». 0 : la boule telle quelle ; plus haut, ses bords deviennent transparents
    /// et le fondu gagne vers le centre (1 : il part du centre), elle prend moins de place ; le
    /// cœur reste vif. (Pas écrit à 0 : les lumières d'avant gardent le même texte, et la carte
    /// la même signature.)
    #[serde(rename = "bords_boule", skip_serializing_if = "no_ball")]
    pub ball_edge: f32,
}

fn no_ball(v: &f32) -> bool {
    *v == 0.0
}

impl Default for PlacedLight {
    fn default() -> Self {
        Self {
            id: 0,
            uid: 0,
            name: "Lumière".into(),
            kind: Kind::Point,
            on: true,
            position: [0.0; 3],
            direction: [0.0, -1.0, 0.0],
            color: [1.0; 3],
            intensity: 1.0,
            radius: 6.0,
            range: 12.0,
            angle: 35.0,
            edge: 10.0,
            volumetric: true,
            beam: 1.0,
            density: 0.05,
            anisotropy: 0.4,
            beam_fade: None,
            shadows: true,
            bulb: 0.0,
            entities_only: false,
            blocks_only: false,
            gobo: String::new(),
            gobo_rotation: 0.0,
            gobo_echelle: 1.0,
            gobo_inverse: false,
            ball: 0.0,
            ball_edge: 0.0,
        }
    }
}

impl PlacedLight {
    /// Valeurs ramenées dans leurs bornes (fichier modifié à la main, ancienne version).
    pub fn sanitize(&mut self) {
        let f = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        for c in &mut self.color {
            *c = f(*c, 0.0, 1.0, 1.0);
        }
        for p in &mut self.position {
            if !p.is_finite() {
                *p = 0.0;
            }
        }
        let d = Vec3::from(self.direction);
        self.direction = if d.is_finite() && d.length_squared() > 1e-8 {
            d.normalize().to_array()
        } else {
            [0.0, -1.0, 0.0]
        };
        self.intensity = f(self.intensity, 0.0, 20.0, 1.0);
        // (v365) La même portée au plus pour les deux sortes (64 avant pour une ponctuelle),
        // et un faisceau jusqu'à 359° (179 avant).
        self.radius = f(self.radius, 0.1, REACH_MAX, 6.0);
        self.range = f(self.range, 0.1, REACH_MAX, 12.0);
        self.angle = f(self.angle, 1.0, ANGLE_MAX, 35.0);
        self.edge = f(self.edge, 0.0, 60.0, 10.0);
        self.beam = f(self.beam, 0.0, 5.0, 1.0);
        self.density = f(self.density, 0.005, 0.5, 0.05);
        self.anisotropy = f(self.anisotropy, -0.95, 0.95, 0.4);
        self.beam_fade = self.beam_fade.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
        self.bulb = f(self.bulb, 0.0, 2.0, 0.0);
        self.ball = f(self.ball, 0.0, BALL_MAX, 0.0);
        self.ball_edge = f(self.ball_edge, 0.0, 1.0, 0.0);
        self.gobo_rotation = f(self.gobo_rotation, 0.0, 360.0, 0.0);
        self.gobo_echelle = f(self.gobo_echelle, 0.1, 4.0, 1.0);
        if self.entities_only && self.blocks_only {
            self.blocks_only = false;
        }
        if self.name.trim().is_empty() {
            self.name = "Lumière".into();
        }
        self.name = self.name.chars().take(40).collect();
    }

    /// Réglages visuels par défaut (nom, sorte, position et direction gardés).
    pub fn reset_look(&mut self) {
        let keep = (
            self.id,
            self.uid,
            self.name.clone(),
            self.kind,
            self.position,
            self.direction,
            self.on,
        );
        *self = Self::default();
        (
            self.id,
            self.uid,
            self.name,
            self.kind,
            self.position,
            self.direction,
            self.on,
        ) = keep;
    }

    /// (v224) Chunk où elle se trouve.
    pub fn chunk(&self) -> [i32; 2] {
        [
            (self.position[0].floor() as i64).div_euclid(16) as i32,
            (self.position[2].floor() as i64).div_euclid(16) as i32,
        ]
    }

    /// (v224) Son texte, tel qu'il part sur le réseau et dans le paquet d'une carte (sans
    /// l'identifiant de la partie).
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// (v224) Une lumière reçue (texte d'un autre joueur, ou d'une carte), ramenée dans ses
    /// bornes ; `None` si le texte est illisible.
    pub fn from_text(text: &[u8]) -> Option<Self> {
        let mut l: Self = serde_json::from_slice(text).ok()?;
        l.sanitize();
        Some(l)
    }

    pub fn pos(&self) -> Vec3 {
        Vec3::new(
            self.position[0] as f32,
            self.position[1] as f32,
            self.position[2] as f32,
        )
    }

    /// Portée (rayon ou longueur du faisceau).
    pub fn reach(&self) -> f32 {
        match self.kind {
            Kind::Point => self.radius,
            Kind::Spot => self.range,
        }
    }

    /// (v365) Change sa portée (blocs), quelle que soit sa sorte.
    pub fn set_reach(&mut self, v: f32) {
        match self.kind {
            Kind::Point => self.radius = v,
            Kind::Spot => self.range = v,
        }
    }

    /// (v365) « Que l'un puisse se transformer en l'autre » : change de sorte en gardant tout
    /// le reste (place, couleur, intensité, rayons, ombres, boule), et la même portée. Un
    /// projecteur retrouve le faisceau qu'il avait (35° s'il n'en a jamais eu), vers où il
    /// pointait (le bas par défaut).
    pub fn set_kind(&mut self, kind: Kind) {
        if kind != self.kind {
            let reach = self.reach();
            self.kind = kind;
            self.set_reach(reach);
        }
    }

    /// (v365) L'angle de son faisceau (degrés, angle total) : 360 pour une lumière ponctuelle.
    pub fn beam_angle(&self) -> f32 {
        match self.kind {
            Kind::Point => ANGLE_ALL,
            Kind::Spot => self.angle,
        }
    }

    /// (v365) Règle l'angle de son faisceau : ouverte à 360°, elle devient une lumière
    /// ponctuelle (son dernier faisceau est gardé pour le jour où elle redevient projecteur) ;
    /// en dessous, un projecteur de cet angle.
    pub fn set_beam_angle(&mut self, deg: f32) {
        if deg > ANGLE_MAX + 0.5 {
            self.set_kind(Kind::Point);
        } else {
            self.set_kind(Kind::Spot);
            self.angle = deg.clamp(1.0, ANGLE_MAX);
        }
    }

    /// (v365) La concentration de ses rayons près de la source (0 … 1) : celle qu'on lui a
    /// réglée, sinon celle de sa sorte (0 pour un projecteur, 1 pour une lumière ponctuelle).
    pub fn beam_fade_shown(&self) -> f32 {
        self.beam_fade.unwrap_or(match self.kind {
            Kind::Point => 1.0,
            Kind::Spot => 0.0,
        })
    }

    /// (v365) Porte-t-elle un gobo ? Un projecteur de moins de 180°.
    pub fn takes_gobo(&self) -> bool {
        self.kind == Kind::Spot && self.angle <= GOBO_MAX_ANGLE
    }

    /// Angle intérieur du cône (pleine lumière) : l'angle moins la douceur du bord.
    pub fn inner_angle(&self) -> f32 {
        (self.angle - self.edge).max(1.0).min(self.angle)
    }

    /// Lumière pour le rendu ; `gobo` : couche du motif nommé, s'il existe.
    pub fn to_dyn(&self, gobo: Option<u32>) -> DynLight {
        let lin = self.color.map(|c| c.clamp(0.0, 1.0).powf(2.2));
        DynLight {
            id: self.id,
            kind: match self.kind {
                Kind::Point => DynKind::Point,
                Kind::Spot => DynKind::Spot,
            },
            pos: self.pos().to_array(),
            dir: self.direction,
            color: lin,
            intensity: self.intensity,
            range: self.reach(),
            outer_deg: self.angle,
            inner_deg: self.inner_angle(),
            entities_only: self.entities_only,
            blocks_only: self.blocks_only,
            bulb: self.bulb,
            shadows: self.shadows,
            inside_block: false,
            owner: 0,
            beam: if self.volumetric { self.beam } else { 0.0 },
            density: self.density,
            anisotropy: self.anisotropy,
            beam_fade: self.beam_fade,
            gobo: if self.takes_gobo() { gobo } else { None },
            gobo_rotation: self.gobo_rotation.to_radians(),
            gobo_scale: self.gobo_echelle,
            gobo_invert: self.gobo_inverse,
        }
    }
}

/// Contenu de `lumieres.json`.
#[derive(Serialize, Deserialize, Default)]
struct SceneFile {
    version: u32,
    #[serde(rename = "lumieres")]
    lights: Vec<PlacedLight>,
}

/// (v224) Identifiant neuf d'une lumière (jamais 0).
pub fn fresh_uid() -> u64 {
    rand::random::<u64>() | 1
}

/// (v224) Identifiants des lumières d'un fichier d'avant la v224 (aucun), ou en double : tirés
/// de leur place dans le fichier et de leur contenu, les mêmes sur tous les PC qui ont ce
/// fichier (le propriétaire d'un serveur et ceux qui ont reçu sa carte).
fn settle_uids(v: &mut [PlacedLight]) {
    let mut seen = std::collections::HashSet::new();
    for (k, l) in v.iter_mut().enumerate() {
        if l.uid != 0 && seen.insert(l.uid) {
            continue;
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ k as u64;
        l.uid = 0;
        for b in l.to_text().bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        // (Encore pris : un autre de la même suite.)
        while h == 0 || !seen.insert(h | 1) {
            h = h.wrapping_mul(0x0100_0000_01b3).wrapping_add(1);
        }
        l.uid = h | 1;
    }
}

/// Lumières d'un monde, relues de son dossier (aucune si le fichier manque ou est abîmé :
/// rien ne passe d'un monde à l'autre).
pub fn load_scene(dir: &Path) -> Vec<PlacedLight> {
    let path = dir.join(SCENE_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match serde_json::from_str::<SceneFile>(&text) {
        Ok(f) => {
            let mut v = f.lights;
            v.truncate(MAX_PLACED);
            for l in &mut v {
                l.sanitize();
            }
            settle_uids(&mut v);
            log::info!("{} lumière(s) relue(s) pour ce monde", v.len());
            v
        }
        Err(e) => {
            log::warn!("{} illisible ({e}) : aucune lumière", path.display());
            Vec::new()
        }
    }
}

/// Enregistre les lumières d'un monde (fichier supprimé s'il n'y en a plus).
pub fn save_scene(dir: &Path, lights: &[PlacedLight]) -> std::io::Result<()> {
    let path = dir.join(SCENE_FILE);
    if lights.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let f = SceneFile {
        version: 1,
        lights: lights.to_vec(),
    };
    let text = serde_json::to_string_pretty(&f).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// Réglages généraux de l'éditeur et du rendu des lumières.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightSettings {
    pub render: DynSettings,
    /// Guides (portée, cône) dessinés dans le monde quand l'éditeur est ouvert.
    pub guides: bool,
    /// Lumières automatiques sur les blocs lumineux (expérimental).
    pub auto: bool,
    /// Seulement les blocs lumineux qui touchent l'air (les autres ne se voient pas).
    pub auto_culling: bool,
    pub auto_shadows: bool,
    pub auto_intensity: f32,
    /// Portée des lumières automatiques (multiplie celle de chaque bloc).
    pub auto_reach: f32,
    /// Rayon de recherche autour de la caméra (blocs) et nombre maximal.
    pub auto_radius: u32,
    pub auto_max: u32,
    /// (v365) « Tes changements doivent affecter aussi toutes les lumières du jeu quand
    /// l'option torches ponctuelles est activée » : les lumières des torches, lanternes et
    /// blocs lumineux sont la même lumière ponctuelle que celles de l'éditeur
    /// (`Lights::auto_model`), avec ses réglages, les mêmes pour toutes : des rayons (éteints
    /// par défaut, comme avant), leur force et leur concentration près de la source, une
    /// boule de lumière (aucune par défaut) et le fondu de ses bords, la douceur de ses
    /// ombres (0 : le réglage général).
    pub auto_volumetric: bool,
    pub auto_beam: f32,
    pub auto_beam_fade: f32,
    pub auto_ball: f32,
    pub auto_ball_edge: f32,
    pub auto_bulb: f32,
    /// L'avertissement « expérimental » a été lu.
    pub auto_warned: bool,
    /// (v217) Distance (blocs) jusqu'à laquelle les joueurs et les PNJ font leur ombre, au
    /// soleil comme aux lumières : 128 par défaut, la portée des rayons.
    pub player_shadow_distance: f32,
}

/// (v217) Bornes de `LightSettings::player_shadow_distance` (blocs).
pub const PLAYER_SHADOW_MIN: f32 = 16.0;
pub const PLAYER_SHADOW_MAX: f32 = 256.0;

/// (v215) Réglages des lumières de Viendax au 21 novembre, devenus ceux du jeu par défaut
/// (« mes réglages actuels doivent être ceux par défaut ») : qualité « Rapide » mais rayons
/// jusqu'à 128 blocs, style « Net », plus intenses et plus brillants que ceux d'IRLights.
fn default_render() -> DynSettings {
    DynSettings {
        intensity: 1.448_895_3,
        specular: 1.202_566_5,
        toon: false,
        toon_bands: 4,
        toon_smooth: 0.5,
        shadows: true,
        block_shadows: false,
        entity_shadows: true,
        shadow_quality: 0,
        shadow_cache: true,
        softness: 0.196_201_12,
        bake_budget: 15,
        volumetric: true,
        vl_intensity: 1.0,
        vl_steps: 16,
        vl_scale: 4,
        vl_max_dist: 128.0,
        vl_tip_boost: 1.0,
        vl_tip_radius: 1.5,
        vl_shadows: false,
        // (v236) 1 (4 avant) : voir `QUALITY`.
        vl_shadow_stride: 1,
        vl_noise: false,
        vl_noise_amount: 0.6,
        vl_noise_scale: 2.0,
        vl_noise_speed: 0.25,
        vl_noise_morph: 0.0,
        vl_noise_stride: 4,
        vl_dither_temporal: true,
        // (v295) Décoché par défaut : voir `eclairage_demi2`.
        half_lighting: false,
    }
}

impl Default for LightSettings {
    fn default() -> Self {
        Self {
            render: default_render(),
            guides: true,
            auto: false,
            auto_culling: true,
            auto_shadows: false,
            auto_intensity: 1.0,
            auto_reach: 1.0,
            auto_radius: 50,
            auto_max: 200,
            auto_volumetric: false,
            auto_beam: 1.0,
            auto_beam_fade: 1.0,
            auto_ball: 0.0,
            auto_ball_edge: 0.0,
            auto_bulb: 0.0,
            auto_warned: false,
            player_shadow_distance: 128.0,
        }
    }
}

impl LightSettings {
    pub fn load(root: &Path) -> Self {
        let text = std::fs::read_to_string(root.join(SETTINGS_FILE)).unwrap_or_default();
        Self::parse(&text)
    }

    fn parse(text: &str) -> Self {
        let kv = minelib_assets::parse_kv(text);
        let mut s = Self::default();
        let b = |k: &str, d: bool| kv.get(k).map_or(d, |v| v == "true" || v == "1");
        let f = |k: &str, d: f32, lo: f32, hi: f32| {
            kv.get(k)
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .map_or(d, |v| v.clamp(lo, hi))
        };
        let u = |k: &str, d: u32, lo: u32, hi: u32| {
            kv.get(k)
                .and_then(|v| v.parse::<u32>().ok())
                .map_or(d, |v| v.clamp(lo, hi))
        };
        let r = &mut s.render;
        // (v215) Ce qui manque au fichier prend les valeurs par défaut du jeu.
        let d = default_render();
        r.intensity = f("intensite", d.intensity, 0.0, 4.0);
        r.specular = f("reflets", d.specular, 0.0, 4.0);
        r.toon = b("bandes", d.toon);
        r.toon_bands = u("bandes_nombre", d.toon_bands, 2, 8);
        r.toon_smooth = f("bandes_douceur", d.toon_smooth, 0.0, 0.5);
        r.shadows = b("ombres", d.shadows);
        r.block_shadows = b("ombres_blocs", d.block_shadows);
        r.entity_shadows = b("ombres_joueurs", d.entity_shadows);
        r.shadow_quality = u("ombres_qualite", d.shadow_quality as u32, 0, 3) as u8;
        r.shadow_cache = b("ombres_cache", d.shadow_cache);
        r.softness = f("ombres_douceur", d.softness, 0.0, 0.8);
        r.bake_budget = u("ombres_budget", d.bake_budget, 1, 64);
        r.volumetric = b("rayons", d.volumetric);
        r.vl_intensity = f("rayons_intensite", d.vl_intensity, 0.0, 5.0);
        r.vl_steps = u("rayons_pas", d.vl_steps, 8, 96);
        r.vl_scale = if u("rayons_resolution", d.vl_scale, 2, 4) >= 3 {
            4
        } else {
            2
        };
        // (v295) « Le bloc se met à revibrer » : l'éclairage en demi-résolution, gardé quand il
        // était un peu plus rapide (0,98 ms contre 1,05 ms sur sa carte), l'était justement
        // quand le bloc de feuillage autour de sa lumière vibrait (de 18 h 16 min 50 à 18 h 18
        // min 35, et à 7 h 01). Décoché par défaut ; nouvelle clé : l'ancienne (cochée, le
        // défaut d'avant) n'est pas reprise.
        r.half_lighting = b("eclairage_demi2", d.half_lighting);
        r.vl_max_dist = f("rayons_distance", d.vl_max_dist, 8.0, 256.0);
        r.vl_tip_boost = f("rayons_lueur", d.vl_tip_boost, 0.0, 4.0);
        r.vl_tip_radius = f("rayons_lueur_rayon", d.vl_tip_radius, 0.1, 4.0);
        r.vl_shadows = b("rayons_ombres", d.vl_shadows);
        // (v236) Nouvelle clé : l'ancienne (4, le défaut d'avant) n'est pas reprise, voir
        // `QUALITY`.
        r.vl_shadow_stride = u("rayons_ombres_pas2", d.vl_shadow_stride, 1, 8);
        r.vl_noise = b("rayons_bruit", d.vl_noise);
        r.vl_noise_amount = f("rayons_bruit_part", d.vl_noise_amount, 0.2, 1.0);
        r.vl_noise_scale = f("rayons_bruit_taille", d.vl_noise_scale, 0.25, 6.0);
        r.vl_noise_speed = f("rayons_bruit_vitesse", d.vl_noise_speed, 0.0, 3.0);
        r.vl_noise_morph = f("rayons_bruit_metamorphose", d.vl_noise_morph, 0.0, 3.0);
        r.vl_noise_stride = u("rayons_bruit_pas", d.vl_noise_stride, 1, 8);
        r.vl_dither_temporal = b("rayons_tramage", d.vl_dither_temporal);
        let dd = Self::default();
        s.guides = b("guides", dd.guides);
        s.auto = b("auto", dd.auto);
        s.auto_culling = b("auto_cachees", dd.auto_culling);
        s.auto_shadows = b("auto_ombres", dd.auto_shadows);
        s.auto_intensity = f("auto_intensite", dd.auto_intensity, 0.0, 4.0);
        s.auto_reach = f("auto_portee", dd.auto_reach, 0.25, 3.0);
        s.auto_radius = u("auto_rayon", dd.auto_radius, 8, 128);
        s.auto_max = u("auto_max", dd.auto_max, 1, 240);
        s.auto_volumetric = b("auto_rayons", dd.auto_volumetric);
        s.auto_beam = f("auto_force_rayons", dd.auto_beam, 0.0, 5.0);
        s.auto_beam_fade = f("auto_rayons_pres_source", dd.auto_beam_fade, 0.0, 1.0);
        s.auto_ball = f("auto_boule", dd.auto_ball, 0.0, BALL_MAX);
        s.auto_ball_edge = f("auto_bords_boule", dd.auto_ball_edge, 0.0, 1.0);
        s.auto_bulb = f("auto_douceur_ombres", dd.auto_bulb, 0.0, 2.0);
        s.auto_warned = b("auto_lu", dd.auto_warned);
        s.player_shadow_distance = f(
            "ombres_joueurs_distance",
            dd.player_shadow_distance,
            PLAYER_SHADOW_MIN,
            PLAYER_SHADOW_MAX,
        )
        .round();
        s
    }

    fn to_text(self) -> String {
        let r = &self.render;
        let mut out = String::from(
            "# Réglages des lumières (éditeur de lumières, touche L). Supprimer ce fichier \
             remet les valeurs par défaut.\n",
        );
        let mut kv = |k: &str, v: String| {
            out.push_str(k);
            out.push('=');
            out.push_str(&v);
            out.push('\n');
        };
        kv("intensite", r.intensity.to_string());
        kv("reflets", r.specular.to_string());
        kv("bandes", r.toon.to_string());
        kv("bandes_nombre", r.toon_bands.to_string());
        kv("bandes_douceur", r.toon_smooth.to_string());
        kv("ombres", r.shadows.to_string());
        kv("ombres_blocs", r.block_shadows.to_string());
        kv("ombres_joueurs", r.entity_shadows.to_string());
        kv("ombres_qualite", r.shadow_quality.to_string());
        kv("ombres_cache", r.shadow_cache.to_string());
        kv("ombres_douceur", r.softness.to_string());
        kv("ombres_budget", r.bake_budget.to_string());
        kv("rayons", r.volumetric.to_string());
        kv("rayons_intensite", r.vl_intensity.to_string());
        kv("rayons_pas", r.vl_steps.to_string());
        kv("rayons_resolution", r.vl_scale.to_string());
        kv("eclairage_demi2", r.half_lighting.to_string());
        kv("rayons_distance", r.vl_max_dist.to_string());
        kv("rayons_lueur", r.vl_tip_boost.to_string());
        kv("rayons_lueur_rayon", r.vl_tip_radius.to_string());
        kv("rayons_ombres", r.vl_shadows.to_string());
        kv("rayons_ombres_pas2", r.vl_shadow_stride.to_string());
        kv("rayons_bruit", r.vl_noise.to_string());
        kv("rayons_bruit_part", r.vl_noise_amount.to_string());
        kv("rayons_bruit_taille", r.vl_noise_scale.to_string());
        kv("rayons_bruit_vitesse", r.vl_noise_speed.to_string());
        kv("rayons_bruit_metamorphose", r.vl_noise_morph.to_string());
        kv("rayons_bruit_pas", r.vl_noise_stride.to_string());
        kv("rayons_tramage", r.vl_dither_temporal.to_string());
        kv("guides", self.guides.to_string());
        kv("auto", self.auto.to_string());
        kv("auto_cachees", self.auto_culling.to_string());
        kv("auto_ombres", self.auto_shadows.to_string());
        kv("auto_intensite", self.auto_intensity.to_string());
        kv("auto_portee", self.auto_reach.to_string());
        kv("auto_rayon", self.auto_radius.to_string());
        kv("auto_max", self.auto_max.to_string());
        kv("auto_rayons", self.auto_volumetric.to_string());
        kv("auto_force_rayons", self.auto_beam.to_string());
        kv("auto_rayons_pres_source", self.auto_beam_fade.to_string());
        kv("auto_boule", self.auto_ball.to_string());
        kv("auto_bords_boule", self.auto_ball_edge.to_string());
        kv("auto_douceur_ombres", self.auto_bulb.to_string());
        kv("auto_lu", self.auto_warned.to_string());
        kv(
            "ombres_joueurs_distance",
            self.player_shadow_distance.to_string(),
        );
        out
    }

    pub fn save(&self, root: &Path) {
        if let Err(e) = std::fs::write(root.join(SETTINGS_FILE), self.to_text()) {
            log::warn!("réglages des lumières non enregistrés : {e}");
        }
    }
}

/// Préréglages de qualité : (pas des rayons, distance des rayons, pas entre deux ombres,
/// pas entre deux bruits, ombres des rayons, qualité des ombres, ombres des blocs) — les
/// mêmes qu'IRLights. (v236) L'ombre est lue à chaque pas dans tous (avant : un pas sur
/// quatre en Rapide, sur deux en Équilibré) : « c'est trop pixelisé sous certains angles ».
/// Avec 16 pas, une lecture tous les 4 tombait tous les 15 blocs le long du regard dans une
/// lumière de 31 blocs de rayon : les rayons qui passent par les trous d'un feuillage étaient
/// faits de gros pavés. Lues à chaque pas, ce sont des rayons nets (un peu plus de travail
/// pour la carte : 16 lectures au lieu de 5 par lumière et par pixel des rayons).
pub const QUALITY_NAMES: [&str; 4] = ["Rapide", "Équilibré", "Qualité", "Ultra"];
const QUALITY: [(u32, f32, u32, u32, bool, u8, bool); 4] = [
    (16, 48.0, 1, 4, false, 0, false),
    (48, 96.0, 1, 2, true, 1, true),
    (56, 128.0, 1, 2, true, 2, true),
    (64, 192.0, 1, 1, true, 2, true),
];
/// Styles des rayons : (bruit, part, taille, vitesse, lueur à la source, rayon de la lueur).
pub const STYLE_NAMES: [&str; 3] = ["Net", "Poussiéreux", "Enfumé"];
const STYLE: [(bool, f32, f32, f32, f32, f32); 3] = [
    (false, 0.6, 2.0, 0.25, 1.0, 1.5),
    (true, 0.6, 2.0, 0.25, 1.5, 1.5),
    (true, 1.0, 0.5, 3.0, 2.0, 2.0),
];

/// Préréglage de qualité qui correspond aux réglages (`None` : réglages personnels).
pub fn quality_preset(r: &DynSettings) -> Option<usize> {
    QUALITY.iter().position(|q| {
        r.vl_steps == q.0
            && r.vl_max_dist == q.1
            && r.vl_shadow_stride == q.2
            && r.vl_noise_stride == q.3
            && r.vl_shadows == q.4
            && r.shadow_quality == q.5
            && r.block_shadows == q.6
    })
}

pub fn apply_quality(r: &mut DynSettings, i: usize) {
    if let Some(q) = QUALITY.get(i) {
        r.vl_steps = q.0;
        r.vl_max_dist = q.1;
        r.vl_shadow_stride = q.2;
        r.vl_noise_stride = q.3;
        r.vl_shadows = q.4;
        r.shadow_quality = q.5;
        r.block_shadows = q.6;
    }
}

/// Style des rayons qui correspond aux réglages (sans bruit, sa forme ne compte pas).
pub fn style_preset(r: &DynSettings) -> Option<usize> {
    STYLE.iter().position(|s| {
        r.vl_noise == s.0
            && (!r.vl_noise
                || (r.vl_noise_amount == s.1 && r.vl_noise_scale == s.2 && r.vl_noise_speed == s.3))
            && r.vl_tip_boost == s.4
            && r.vl_tip_radius == s.5
    })
}

pub fn apply_style(r: &mut DynSettings, i: usize) {
    if let Some(s) = STYLE.get(i) {
        r.vl_noise = s.0;
        r.vl_noise_amount = s.1;
        r.vl_noise_scale = s.2;
        r.vl_noise_speed = s.3;
        r.vl_tip_boost = s.4;
        r.vl_tip_radius = s.5;
    }
}

// ---------------------------------------------------------------- gobos

/// Un motif de gobo : fourni par le jeu ou image du dossier du joueur.
pub struct Gobo {
    pub name: String,
    pub builtin: bool,
    pub image: GoboImage,
}

/// Motifs fournis : (nom, dessin).
const BUILTIN: [&str; 10] = [
    "Fenêtre",
    "Stores",
    "Feuillage",
    "Grille",
    "Barreaux",
    "Étoile",
    "Anneaux",
    "Points",
    "Vitrail",
    "Rond doux",
];

/// Dessine le motif fourni `k` (blanc : la lumière passe).
fn builtin_gobo(k: usize) -> GoboImage {
    const S: usize = 256;
    let mut luma = vec![0u8; S * S];
    let hash = |x: i32, y: i32| -> f32 {
        let mut h = (x as u32).wrapping_mul(0x9e37_79b9) ^ (y as u32).wrapping_mul(0x85eb_ca6b);
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        h ^= h >> 12;
        (h & 0xffff) as f32 / 65535.0
    };
    let noise = |x: f32, y: f32| -> f32 {
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (ux, uy) = (s(fx), s(fy));
        let a = hash(ix, iy) + (hash(ix + 1, iy) - hash(ix, iy)) * ux;
        let b = hash(ix, iy + 1) + (hash(ix + 1, iy + 1) - hash(ix, iy + 1)) * ux;
        a + (b - a) * uy
    };
    // Cellules du vitrail : 18 germes.
    let seeds: Vec<(f32, f32)> = (0..18)
        .map(|i| (hash(i, 7) * S as f32, hash(i, 13) * S as f32))
        .collect();
    for y in 0..S {
        for x in 0..S {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = (fx / S as f32 * 2.0 - 1.0, fy / S as f32 * 2.0 - 1.0);
            let r = (u * u + v * v).sqrt();
            let a = v.atan2(u);
            let on = |b: bool| if b { 1.0 } else { 0.0 };
            let val: f32 = match k {
                // Fenêtre : quatre carreaux dans un cadre.
                0 => {
                    let m = 22.0;
                    let bar = 10.0;
                    let inside = fx > m && fx < S as f32 - m && fy > m && fy < S as f32 - m;
                    let mid = (fx - S as f32 / 2.0).abs() < bar / 2.0
                        || (fy - S as f32 / 2.0).abs() < bar / 2.0;
                    on(inside && !mid)
                }
                // Stores : lames horizontales.
                1 => on((fy / 24.0).fract() > 0.38),
                // Feuillage : taches de lumière entre les feuilles.
                2 => {
                    let n = noise(fx / 22.0, fy / 22.0) * 0.6
                        + noise(fx / 9.0 + 17.0, fy / 9.0 + 3.0) * 0.4;
                    ((n - 0.52) * 9.0).clamp(0.0, 1.0)
                }
                // Grille : carreaux séparés par des traits.
                3 => on((fx / 32.0).fract() > 0.14 && (fy / 32.0).fract() > 0.14),
                // Barreaux : traits verticaux.
                4 => on((fx / 36.0).fract() > 0.22),
                // Étoile à cinq branches.
                5 => {
                    let k5 = (a + std::f32::consts::FRAC_PI_2)
                        .rem_euclid(std::f32::consts::TAU / 5.0)
                        / (std::f32::consts::TAU / 5.0);
                    let edge = 0.42 + 0.48 * (1.0 - (k5 * 2.0 - 1.0).abs());
                    on(r < edge * 0.95)
                }
                // Anneaux concentriques.
                6 => on((r * 6.0).fract() > 0.45 && r < 1.0),
                // Points.
                7 => {
                    let (cx, cy) = ((fx / 32.0).fract() - 0.5, (fy / 32.0).fract() - 0.5);
                    on(cx * cx + cy * cy < 0.09)
                }
                // Vitrail : cellules séparées par des plombs, teintes de gris différentes.
                8 => {
                    let mut d1 = f32::MAX;
                    let mut d2 = f32::MAX;
                    let mut best = 0;
                    for (i, (sx, sy)) in seeds.iter().enumerate() {
                        let d = ((fx - sx).powi(2) + (fy - sy).powi(2)).sqrt();
                        if d < d1 {
                            d2 = d1;
                            d1 = d;
                            best = i;
                        } else if d < d2 {
                            d2 = d;
                        }
                    }
                    if d2 - d1 < 4.0 || r > 0.98 {
                        0.0
                    } else {
                        0.45 + 0.55 * hash(best as i32, 3)
                    }
                }
                // Rond doux : un faisceau rond au bord estompé.
                _ => (1.0 - ((r - 0.55) / 0.4).clamp(0.0, 1.0)).powf(1.5),
            };
            luma[y * S + x] = (val.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    GoboImage {
        width: S as u32,
        height: S as u32,
        luma,
    }
}

/// Motifs disponibles : ceux du jeu, puis les images PNG du dossier `gobos`.
pub fn load_gobos(root: &Path) -> Vec<Gobo> {
    let mut out: Vec<Gobo> = BUILTIN
        .iter()
        .enumerate()
        .map(|(k, name)| Gobo {
            name: (*name).into(),
            builtin: true,
            image: builtin_gobo(k),
        })
        .collect();
    let dir = root.join(GOBO_DIR);
    let _ = std::fs::create_dir_all(&dir);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .collect();
    files.sort();
    for p in files {
        if out.len() >= minelib_render::MAX_GOBOS {
            break;
        }
        match image::open(&p) {
            Ok(img) => {
                let g = img.to_luma8();
                out.push(Gobo {
                    name: p
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                    builtin: false,
                    image: GoboImage {
                        width: g.width(),
                        height: g.height(),
                        luma: g.into_raw(),
                    },
                });
            }
            Err(e) => log::warn!("gobo {} illisible : {e}", p.display()),
        }
    }
    out
}

// ---------------------------------------------------------------- lumières automatiques

/// Lumière posée automatiquement sur un bloc lumineux.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoLight {
    pub pos: Vec3,
    /// Couleur (sRGB, la plus forte composante à 255).
    pub rgb: [u8; 3],
    /// Force propre du bloc (0..1 : sa composante la plus forte).
    pub strength: f32,
    pub radius: f32,
    /// Au centre d'un bloc plein (sa case ne lui fait pas d'ombre).
    pub inside: bool,
}

/// Blocs lumineux autour de `cam` (dans `radius` blocs) : torches (à leur flamme) et blocs
/// lumineux (au centre). Les blocs pleins entourés d'autres blocs pleins ne se voient pas
/// (`culling`) ; un amas de blocs pleins de même couleur (lave, pierre lumineuse) donne une
/// seule lumière par cube de 4 blocs. Triés du plus proche au plus loin. Renvoie aussi le
/// nombre de blocs lumineux trouvés.
pub fn scan_auto(world: &World, cam: Vec3, radius: f32, culling: bool) -> (Vec<AutoLight>, usize) {
    use minelib_world::{ChunkPos, CHUNK_SIZE};
    let mut out = Vec::new();
    let mut found = 0;
    let near = |p: Vec3| p.distance_squared(cam) < radius * radius;
    let mut seen = std::collections::HashSet::new();
    for (p, t) in world.torches() {
        let id = world.get(p[0], p[1], p[2]);
        let pos = Vec3::from(crate::session::flame_center(id, p));
        if !near(pos) {
            continue;
        }
        seen.insert(p);
        found += 1;
        let c = world.torch_color(&t);
        let m = c.iter().copied().max().unwrap_or(1).max(1) as u32;
        out.push(AutoLight {
            pos,
            rgb: c.map(|v| (v as u32 * 255 / m) as u8),
            strength: 1.0,
            radius: 10.0,
            inside: false,
        });
    }
    // Amas : (cube de 4, couleur) → (somme des positions, nombre).
    let mut clusters: HashMap<([i32; 3], [u8; 3]), (Vec3, u32)> = HashMap::new();
    let r = (radius as i32 + CHUNK_SIZE as i32 - 1) / CHUNK_SIZE as i32;
    let c0 = ChunkPos::containing(cam.x.floor() as i32, cam.z.floor() as i32);
    for cz in c0.z - r..=c0.z + r {
        for cx in c0.x - r..=c0.x + r {
            let Some(ch) = world.chunk(ChunkPos { x: cx, z: cz }) else {
                continue;
            };
            let (ox, oz) = (cx * CHUNK_SIZE as i32, cz * CHUNK_SIZE as i32);
            for ([x, y, z], id) in ch.emitters() {
                let p = [ox + x as i32, y as i32, oz + z as i32];
                let Some(rgb) = id.def().light else { continue };
                if seen.contains(&p) {
                    continue;
                }
                let def = id.def();
                let torch = id.is_torch();
                let pos = if torch {
                    Vec3::from(crate::session::flame_center(id, p))
                } else {
                    Vec3::new(p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5)
                };
                if !near(pos) {
                    continue;
                }
                found += 1;
                if culling && def.full {
                    let open = [
                        [1, 0, 0],
                        [-1, 0, 0],
                        [0, 1, 0],
                        [0, -1, 0],
                        [0, 0, 1],
                        [0, 0, -1],
                    ]
                    .iter()
                    .any(|d| {
                        let n = world.get(p[0] + d[0], p[1] + d[1], p[2] + d[2]);
                        !n.def().full
                    });
                    if !open {
                        continue;
                    }
                }
                let m = rgb.iter().copied().max().unwrap_or(1).max(1) as u32;
                let norm = rgb.map(|v| (v as u32 * 255 / m) as u8);
                if def.full && !torch {
                    let cell = [p[0].div_euclid(4), p[1].div_euclid(4), p[2].div_euclid(4)];
                    let e = clusters.entry((cell, norm)).or_insert((Vec3::ZERO, 0));
                    e.0 += pos;
                    e.1 += 1;
                } else {
                    out.push(AutoLight {
                        pos,
                        rgb: norm,
                        strength: m as f32 / 255.0,
                        radius: 10.0,
                        inside: !torch,
                    });
                }
            }
        }
    }
    for ((_, rgb), (sum, n)) in clusters {
        let pos = sum / n as f32;
        // Plusieurs blocs : une seule lumière un peu plus forte et plus large, au milieu.
        out.push(AutoLight {
            pos,
            rgb,
            strength: (1.0 + 0.1 * (n.min(8) as f32 - 1.0)).min(1.6),
            radius: 12.0 + if n > 1 { 3.0 } else { 0.0 },
            inside: n == 1,
        });
    }
    out.sort_by(|a, b| {
        a.pos
            .distance_squared(cam)
            .total_cmp(&b.pos.distance_squared(cam))
    });
    (out, found)
}

impl LightSettings {
    /// (v365) Le modèle des lumières du jeu (torches, lanternes, blocs lumineux, torche
    /// tenue) quand elles sont de vraies lumières : une lumière ponctuelle de l'éditeur, avec
    /// les réglages de l'onglet Auto. Chacune y met sa place, sa couleur, sa force et sa
    /// portée, puis passe par `PlacedLight::to_dyn` comme une lumière posée : une seule façon
    /// de faire une lumière. Avec les réglages par défaut : la même lumière qu'avant, au bit
    /// près (essai `the_lights_of_the_game_are_point_lights_of_the_editor`).
    pub fn auto_model(&self) -> PlacedLight {
        PlacedLight {
            kind: Kind::Point,
            volumetric: self.auto_volumetric,
            beam: self.auto_beam,
            beam_fade: Some(self.auto_beam_fade),
            bulb: self.auto_bulb,
            ball: self.auto_ball,
            ball_edge: self.auto_ball_edge,
            ..Default::default()
        }
    }
}

/// (v201) Torche tenue, avec les torches en lumières ponctuelles : la même lumière qu'une
/// torche posée (réglages des lumières automatiques), à sa flamme (`rgb`, sRGB). (v202) Avec
/// l'ombre de celui qui la tient, sauf sa main tout contre la flamme. (v365) Faite du même
/// modèle que les torches posées (`LightSettings::auto_model` : ses rayons, la douceur de ses
/// ombres ; pas sa boule de lumière, qui serait devant les yeux de celui qui la tient).
pub fn held_torch(pos: Vec3, rgb: [u8; 3], s: &LightSettings) -> DynLight {
    let m = rgb.iter().copied().max().unwrap_or(1).max(1) as u32;
    let model = PlacedLight {
        id: HELD_TORCH_ID,
        position: [pos.x as f64, pos.y as f64, pos.z as f64],
        intensity: 1.2 * s.auto_intensity,
        radius: 10.0 * s.auto_reach,
        ..s.auto_model()
    };
    DynLight {
        pos: pos.to_array(),
        color: rgb.map(|v| ((v as u32 * 255 / m) as f32 / 255.0).powf(2.2)),
        // (v202) L'ombre des joueurs, celui qui la tient compris (sauf sa main, tout contre
        // la flamme : `NEAR_FLAME`).
        shadows: true,
        owner: crate::flashlight::NEAR_FLAME,
        ..model.to_dyn(None)
    }
}

/// Identifiant de la lumière de la torche tenue (à part des lumières posées et
/// automatiques, et de la lampe torche).
const HELD_TORCH_ID: u64 = 0x7f1a_5410_0000_0002;

/// Identifiant stable d'une lumière automatique (d'après sa position).
fn auto_id(p: Vec3) -> u64 {
    let q = (p * 16.0).round().as_ivec3();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in [q.x, q.y, q.z] {
        h = (h ^ v as u32 as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h | 1 << 63
}

/// Lumières du monde et réglages, tenus par la partie.
pub struct Lights {
    pub scene: Vec<PlacedLight>,
    pub settings: LightSettings,
    pub gobos: Vec<Gobo>,
    root: PathBuf,
    dir: PathBuf,
    next_id: u64,
    /// Changements pas encore enregistrés (enregistrés une seconde après le dernier).
    scene_dirty: bool,
    settings_dirty: bool,
    save_in: f32,
    /// Lumières automatiques trouvées à la dernière recherche, et combien de blocs.
    auto: Vec<AutoLight>,
    pub auto_found: usize,
    auto_timer: f32,
    /// (v201) Où la dernière recherche a été faite (caméra), si elle l'a été.
    auto_center: Option<Vec3>,
    /// Les gobos sont à envoyer à la carte graphique.
    pub gobos_dirty: bool,
    /// (v201) Réglage vidéo « torches en lumières ponctuelles » : les lumières automatiques
    /// remplacent la lumière des blocs autour de soi (voir `torch_swap`).
    pub point_torches: bool,
    /// (v224) Lumières placées chargées (indices dans `scene`, dans son ordre) : proches de
    /// la caméra, dans des chunks chargés (voir `refresh_loaded`). Elles seules sont
    /// allumées et listées dans l'éditeur.
    loaded: Vec<usize>,
    /// (v224) Changements de `scene` (voir `touch_scene`) : le relevé des lumières chargées
    /// est refait au suivant, et chaque fois que la caméra a assez bougé.
    pub scene_gen: u64,
    loaded_at: Option<(u64, Vec3)>,
    /// (v309) Origine des coordonnées locales de la partie (blocs ; voir `World::origin`) :
    /// les lumières de `scene` y sont comptées, `lumieres.json` les garde à leur place
    /// absolue.
    origin: [f64; 3],
}

impl Lights {
    /// (v309) La partie compte depuis l'origine `o` (blocs, voir `World::origin_blocks`) :
    /// les lumières lues (places absolues) y passent ; à faire juste après `load`.
    pub fn set_origin(&mut self, o: [i32; 3]) {
        let o = [o[0] as f64, 0.0, o[2] as f64];
        // (v309) Le décalage le plus court sur la carte bouclée.
        let wrap = minelib_world::lap::wrap_f64;
        let d = [wrap(o[0] - self.origin[0]), 0.0, wrap(o[2] - self.origin[2])];
        self.origin = o;
        for l in &mut self.scene {
            l.position[0] -= d[0];
            l.position[2] -= d[2];
        }
    }

    /// (v309) Place absolue d'une place locale de la partie (pour l'éditeur).
    pub fn abs_of(&self, p: [f64; 3]) -> [f64; 3] {
        // (v309) Sur la carte bouclée.
        let wrap = minelib_world::lap::wrap_f64;
        [wrap(p[0] + self.origin[0]), p[1], wrap(p[2] + self.origin[2])]
    }

    /// (v309) Place locale d'une place absolue.
    pub fn local_of(&self, a: [f64; 3]) -> [f64; 3] {
        // (v309) La plus proche de l'origine, sur la carte bouclée.
        let wrap = minelib_world::lap::wrap_f64;
        [wrap(a[0] - self.origin[0]), a[1], wrap(a[2] - self.origin[2])]
    }
    /// Lumières du monde `dir` (et réglages de `root`, le dossier `.minelib`).
    pub fn load(root: &Path, dir: &Path) -> Self {
        let mut s = Self {
            scene: load_scene(dir),
            settings: LightSettings::load(root),
            gobos: load_gobos(root),
            root: root.to_path_buf(),
            dir: dir.to_path_buf(),
            next_id: 1,
            scene_dirty: false,
            settings_dirty: false,
            save_in: 0.0,
            auto: Vec::new(),
            auto_found: 0,
            auto_timer: 0.0,
            auto_center: None,
            gobos_dirty: true,
            point_torches: false,
            loaded: Vec::new(),
            scene_gen: 0,
            loaded_at: None,
            origin: [0.0; 3],
        };
        for i in 0..s.scene.len() {
            s.scene[i].id = s.new_id();
        }
        s
    }

    /// (v224) Lumières placées chargées : indices dans `scene` (dans son ordre), toujours
    /// valides.
    pub fn loaded(&self) -> impl Iterator<Item = usize> + '_ {
        let n = self.scene.len();
        self.loaded.iter().copied().filter(move |&i| i < n)
    }

    /// (v224) Cette lumière (indice dans `scene`) est-elle chargée ?
    pub fn is_loaded(&self, i: usize) -> bool {
        self.loaded.binary_search(&i).is_ok()
    }

    /// (v224) Relevé des lumières chargées : celles dont le chunk est chargé et dont la portée
    /// arrive à moins de `LOADED_DIST` blocs de la caméra, les `LOADED_MAX` plus proches. Refait
    /// quand la scène change ou que la caméra a bougé de plus de 4 blocs (`force` : toujours).
    pub fn refresh_loaded(&mut self, world: &World, cam: Vec3, force: bool) {
        let fresh = self
            .loaded_at
            .is_some_and(|(g, at)| g == self.scene_gen && at.distance(cam) < 4.0);
        if fresh && !force {
            return;
        }
        self.loaded_at = Some((self.scene_gen, cam));
        let mut near: Vec<(f32, usize)> = self
            .scene
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let d = (l.pos().distance(cam) - l.reach()).max(0.0);
                let [cx, cz] = l.chunk();
                let chunk = minelib_world::ChunkPos { x: cx, z: cz };
                (d <= LOADED_DIST && world.chunk(chunk).is_some()).then_some((d, i))
            })
            .collect();
        if near.len() > LOADED_MAX {
            near.select_nth_unstable_by(LOADED_MAX, |a, b| a.0.total_cmp(&b.0));
            near.truncate(LOADED_MAX);
        }
        self.loaded = near.into_iter().map(|(_, i)| i).collect();
        self.loaded.sort_unstable();
    }

    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// (v224) `f` avec la scène et de quoi donner un identifiant de partie aux lumières qui
    /// arrivent (voir `lightnet::LightSync::hear`).
    pub fn with_scene<R>(
        &mut self,
        f: impl FnOnce(&mut Vec<PlacedLight>, &mut dyn FnMut() -> u64) -> R,
    ) -> R {
        let next = &mut self.next_id;
        let mut new_id = || {
            *next += 1;
            *next
        };
        f(&mut self.scene, &mut new_id)
    }

    /// Les lumières ont changé : enregistrées bientôt (et, v224, les lumières chargées
    /// relevées de nouveau ; partagées sur un serveur, voir `lightnet`).
    pub fn touch_scene(&mut self) {
        self.scene_dirty = true;
        self.save_in = 1.0;
        self.scene_gen += 1;
    }

    pub fn touch_settings(&mut self) {
        self.settings_dirty = true;
        self.save_in = 1.0;
    }

    /// Relit le dossier des gobos (bouton « Actualiser »).
    pub fn reload_gobos(&mut self) {
        self.gobos = load_gobos(&self.root);
        self.gobos_dirty = true;
    }

    pub fn gobo_dir(&self) -> PathBuf {
        self.root.join(GOBO_DIR)
    }

    /// Couche du gobo nommé.
    pub fn gobo_layer(&self, name: &str) -> Option<u32> {
        if name.is_empty() {
            return None;
        }
        self.gobos
            .iter()
            .position(|g| g.name == name)
            .map(|i| i as u32)
    }

    /// Enregistre tout de suite ce qui a changé.
    pub fn save_now(&mut self) {
        if self.scene_dirty {
            self.scene_dirty = false;
            // (v309) À leur place absolue.
            let abs: Vec<PlacedLight> = self
                .scene
                .iter()
                .map(|l| {
                    let mut l = l.clone();
                    l.position = self.abs_of(l.position);
                    l
                })
                .collect();
            if let Err(e) = save_scene(&self.dir, &abs) {
                log::warn!("lumières non enregistrées : {e}");
            }
        }
        if self.settings_dirty {
            self.settings_dirty = false;
            self.settings.save(&self.root);
        }
    }

    /// Une image : enregistrement différé, recherche des lumières automatiques (4 fois par
    /// seconde).
    /// Enregistrement différé, et recherche des lumières automatiques (4 fois par seconde)
    /// si elles sont activées et que les lumières servent (`active` : pas en mode FPS).
    pub fn update(&mut self, dt: f32, world: &World, cam: Vec3, active: bool) {
        if self.scene_dirty || self.settings_dirty {
            self.save_in -= dt;
            if self.save_in <= 0.0 {
                self.save_now();
            }
        }
        self.refresh_loaded(world, cam, false);
        if self.auto_on() && active {
            self.auto_timer -= dt;
            if self.auto_timer <= 0.0 {
                self.auto_timer = 0.25;
                let (v, found) = scan_auto(
                    world,
                    cam,
                    self.settings.auto_radius as f32,
                    self.settings.auto_culling,
                );
                self.auto = v;
                self.auto_found = found;
                self.auto_center = Some(cam);
            }
        } else if self.auto_center.is_some() || !self.auto.is_empty() {
            self.auto.clear();
            self.auto_found = 0;
            self.auto_center = None;
            self.auto_timer = 0.0;
        }
    }

    /// Lumières automatiques demandées : dans l'éditeur, ou par le réglage vidéo des
    /// torches en lumières ponctuelles (v201).
    fn auto_on(&self) -> bool {
        self.settings.auto || self.point_torches
    }

    /// (v201) Torches en lumières ponctuelles : combien peuvent avoir leurs cartes d'ombre
    /// (six cases chacune : les murs arrêtent leur lumière, comme celle des blocs), avec la
    /// place que prennent les lumières posées et une lampe ou une torche tenue.
    fn point_cap(&self) -> usize {
        let table = minelib_render::SHADOW_QUALITY;
        let q = (self.settings.render.shadow_quality as usize).min(table.len() - 1);
        let (atlas, tile) = table[q];
        let per = (atlas / tile.max(1)) as usize;
        let placed: usize = self
            .loaded()
            .map(|i| &self.scene[i])
            .filter(|l| l.on)
            .map(|l| {
                if l.kind == Kind::Spot && l.angle <= 120.0 {
                    1
                } else {
                    6
                }
            })
            .sum();
        (per * per).saturating_sub(placed + 6) / 6
    }

    /// (v201) Torches en lumières ponctuelles : centre et rayon de la sphère où chaque bloc
    /// lumineux a sa lumière (la lumière des blocs y laisse la place) : celle de la
    /// recherche, ou jusqu'à la dernière lumière gardée quand il y en a plus que de place.
    pub fn torch_swap(&self) -> Option<(Vec3, f32)> {
        let center = self.auto_center.filter(|_| self.point_torches)?;
        let n = self.auto_active();
        let radius = if n < self.auto.len() {
            n.checked_sub(1)
                .map_or(0.0, |last| self.auto[last].pos.distance(center))
        } else {
            self.settings.auto_radius as f32
        };
        (radius > 0.0).then_some((center, radius))
    }

    /// Nombre de lumières automatiques actives.
    pub fn auto_active(&self) -> usize {
        let n = self
            .auto
            .len()
            .min(self.settings.auto_max as usize)
            .min(minelib_render::MAX_DYN_LIGHTS.saturating_sub(self.loaded().count() + 1));
        if self.point_torches {
            n.min(self.point_cap())
        } else {
            n
        }
    }

    /// (v251) Boules de lumière des lumières chargées et allumées qui en ont une (`ball`).
    /// (v365) Des projecteurs aussi (avant : des lumières ponctuelles seulement).
    pub fn balls(&self) -> Vec<Ball> {
        self.loaded()
            .map(|i| &self.scene[i])
            .filter(|l| l.on && l.ball > 0.0)
            .map(|l| Ball {
                at: l.pos().to_array(),
                radius: l.ball,
                color: l.color.map(|c| c.powf(2.2)),
                force: (0.6 + 0.2 * l.intensity).min(2.0),
                edge: l.ball_edge,
            })
            // (v365) Celles des lumières du jeu (torches, blocs lumineux) : la même boule pour
            // toutes (onglet Auto), de la couleur de chacune.
            .chain(
                self.auto
                    .iter()
                    .take(if self.auto_on() && self.settings.auto_ball > 0.0 {
                        self.auto_active()
                    } else {
                        0
                    })
                    .map(|a| Ball {
                        at: a.pos.to_array(),
                        radius: self.settings.auto_ball,
                        color: a.rgb.map(|v| (v as f32 / 255.0).powf(2.2)),
                        force: (0.6 + 0.2 * 1.2 * a.strength * self.settings.auto_intensity).min(2.0),
                        edge: self.settings.auto_ball_edge,
                    }),
            )
            .collect()
    }

    /// Lumières à dessiner : celles du joueur d'abord (elles passent avant pour les ombres),
    /// puis les automatiques les plus proches. (v224) Seulement les lumières placées chargées.
    pub fn frame_lights(&self) -> Vec<DynLight> {
        let mut out: Vec<DynLight> = self
            .loaded()
            .map(|i| &self.scene[i])
            .filter(|l| l.on)
            .map(|l| l.to_dyn(self.gobo_layer(&l.gobo)))
            .collect();
        let s = &self.settings;
        if self.auto_on() {
            // (v365) Chacune est une lumière ponctuelle de l'éditeur (`auto_model`), faite par
            // le même chemin qu'une lumière posée.
            let model = s.auto_model();
            // Ombres : les 8 plus proches au plus (les cartes coûtent cher).
            for (k, a) in self.auto.iter().take(self.auto_active()).enumerate() {
                let l = PlacedLight {
                    id: auto_id(a.pos),
                    color: a.rgb.map(|v| v as f32 / 255.0),
                    intensity: 1.2 * a.strength * s.auto_intensity,
                    radius: a.radius * s.auto_reach,
                    // (v202) Torches en lumières ponctuelles : les joueurs y font leur ombre,
                    // comme sous les torches du jeu de base.
                    shadows: (s.auto_shadows || self.point_torches) && k < 8,
                    ..model.clone()
                };
                out.push(DynLight {
                    // (Sa place telle quelle : celle du modèle passe par la double précision.)
                    pos: a.pos.to_array(),
                    inside_block: a.inside,
                    ..l.to_dyn(None)
                });
            }
        }
        out.truncate(minelib_render::MAX_DYN_LIGHTS);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_survives_saving_and_bad_values_are_tamed() {
        let dir = std::env::temp_dir().join(format!("minelib-lumieres-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = PlacedLight {
            name: "Scène".into(),
            kind: Kind::Spot,
            position: [250_000.25, 70.5, -12.125],
            direction: [0.0, -1.0, 0.0],
            color: [1.0, 0.2, 0.5],
            gobo: "Fenêtre".into(),
            gobo_rotation: 45.0,
            ..Default::default()
        };
        a.id = 99;
        a.uid = 0x1234_5678_9abc_def1;
        let b = PlacedLight::default();
        save_scene(&dir, &[a.clone(), b.clone()]).unwrap();
        let back = load_scene(&dir);
        assert_eq!(back.len(), 2);
        // L'identifiant de partie n'est pas enregistré : le reste revient à l'identique,
        // celui de la carte compris.
        let mut want = a.clone();
        want.id = 0;
        assert_eq!(back[0], want);
        // (v224) Une lumière sans identifiant de carte en reçoit un, toujours le même.
        assert_ne!(back[1].uid, 0);
        assert_ne!(back[1].uid, back[0].uid);
        assert_eq!(load_scene(&dir)[1].uid, back[1].uid);
        let mut b2 = back[1].clone();
        b2.uid = 0;
        assert_eq!(b2, b);
        // Deux lumières au même identifiant (copiées à la main) : la seconde en change.
        save_scene(&dir, &[a.clone(), a.clone()]).unwrap();
        let twins = load_scene(&dir);
        assert_eq!(twins[0].uid, a.uid);
        assert!(twins[1].uid != 0 && twins[1].uid != a.uid);
        // Un fichier plus ancien (champs manquants) ou modifié à la main.
        std::fs::write(
            dir.join(SCENE_FILE),
            r#"{"version":1,"lumieres":[{"nom":"","sorte":"projecteur","intensite":99,
            "angle":-5,"direction":[0,0,0],"entites_seulement":true,"blocs_seulement":true}]}"#,
        )
        .unwrap();
        let l = &load_scene(&dir)[0];
        assert_eq!(l.kind, Kind::Spot);
        assert_eq!(l.intensity, 20.0);
        assert_eq!(l.angle, 1.0);
        assert_eq!(l.direction, [0.0, -1.0, 0.0]);
        assert!(l.entities_only && !l.blocks_only);
        assert_eq!(l.name, "Lumière");
        assert_eq!(l.radius, 6.0, "valeur par défaut");
        // Fichier abîmé : aucune lumière, pas de plantage ; plus de lumière : plus de fichier.
        std::fs::write(dir.join(SCENE_FILE), "{ pas du json").unwrap();
        assert!(load_scene(&dir).is_empty());
        save_scene(&dir, &[]).unwrap();
        assert!(!dir.join(SCENE_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (v215) Les réglages de Viendax (son `lumieres.txt` du 21 novembre) sont ceux du jeu
    /// par défaut : un fichier vide les donne, et le sien redonne les mêmes.
    #[test]
    fn the_default_light_settings_are_viendax_s() {
        let his = "intensite=1.4488953\nreflets=1.2025665\nbandes=false\nbandes_nombre=4\n\
            bandes_douceur=0.5\nombres=true\nombres_blocs=false\nombres_joueurs=true\n\
            ombres_qualite=0\nombres_cache=true\nombres_douceur=0.19620112\nombres_budget=15\n\
            rayons=true\nrayons_intensite=1\nrayons_pas=16\nrayons_resolution=4\n\
            eclairage_demi=true\nrayons_distance=128\nrayons_lueur=1\nrayons_lueur_rayon=1.5\n\
            rayons_ombres=false\nrayons_ombres_pas=4\nrayons_bruit=false\nrayons_bruit_part=0.6\n\
            rayons_bruit_taille=2\nrayons_bruit_vitesse=0.25\nrayons_bruit_metamorphose=0\n\
            rayons_bruit_pas=4\nrayons_tramage=true\nguides=true\nauto=false\nauto_cachees=true\n\
            auto_ombres=false\nauto_intensite=1\nauto_portee=1\nauto_rayon=50\nauto_max=200\n\
            auto_lu=false\n";
        assert_eq!(LightSettings::parse(his), LightSettings::default());
        assert_eq!(LightSettings::parse(""), LightSettings::default());
    }

    /// (v295) « Le bloc se met à revibrer » : l'éclairage en demi-résolution est décoché par
    /// défaut, et l'ancienne clé (cochée chez tout le monde, le défaut d'avant) n'est pas
    /// reprise ; cochée de nouveau à la main, elle est gardée.
    #[test]
    fn half_resolution_lighting_is_off_unless_chosen_again() {
        assert!(!LightSettings::default().render.half_lighting);
        assert!(!LightSettings::parse("eclairage_demi=true\n").render.half_lighting);
        let mut s = LightSettings::default();
        s.render.half_lighting = true;
        let text = s.to_text();
        assert!(text.contains("eclairage_demi2=true"));
        assert!(LightSettings::parse(&text).render.half_lighting);
    }

    #[test]
    fn settings_round_trip_and_presets_are_recognised() {
        let mut s = LightSettings::default();
        // (v215) Les valeurs par défaut (celles de Viendax) : qualité « Rapide » avec des
        // rayons plus longs (réglages personnels), style « Net ».
        assert_eq!(quality_preset(&s.render), None);
        assert_eq!(style_preset(&s.render), Some(0));
        apply_quality(&mut s.render, 0);
        apply_style(&mut s.render, 2);
        s.auto = true;
        s.auto_max = 37;
        s.render.vl_noise_morph = 1.25;
        let back = LightSettings::parse(&s.to_text());
        assert_eq!(back, s);
        assert_eq!(quality_preset(&back.render), Some(0));
        assert_eq!(style_preset(&back.render), Some(2));
        // Une valeur changée à la main : réglages personnels.
        let mut c = back;
        c.render.vl_steps = 33;
        assert_eq!(quality_preset(&c.render), None);
        // Valeurs absurdes ramenées dans leurs bornes.
        let w = LightSettings::parse("rayons_pas=100000\nombres_qualite=9\nintensite=nan\n");
        assert_eq!(w.render.vl_steps, 96);
        assert_eq!(w.render.shadow_quality, 3);
        assert_eq!(
            w.render.intensity,
            LightSettings::default().render.intensity
        );
    }

    #[test]
    fn placed_lights_become_render_lights() {
        let mut l = PlacedLight {
            kind: Kind::Spot,
            angle: 40.0,
            edge: 15.0,
            range: 20.0,
            radius: 3.0,
            color: [1.0, 0.5, 0.0],
            volumetric: false,
            gobo: "x".into(),
            ..Default::default()
        };
        let d = l.to_dyn(Some(4));
        assert_eq!(d.kind, DynKind::Spot);
        assert_eq!(
            d.range, 20.0,
            "un projecteur porte à sa portée, pas à son rayon"
        );
        assert_eq!((d.outer_deg, d.inner_deg), (40.0, 25.0));
        assert_eq!(d.beam, 0.0, "rayons coupés");
        assert_eq!(d.gobo, Some(4));
        assert!((d.color[1] - 0.5f32.powf(2.2)).abs() < 1e-6);
        // Bord plus doux que l'angle : l'intérieur garde 1°.
        l.edge = 60.0;
        assert_eq!(l.inner_angle(), 1.0);
        // Ponctuelle : son rayon, pas de gobo.
        l.kind = Kind::Point;
        let p = l.to_dyn(Some(4));
        assert_eq!((p.range, p.gobo), (3.0, None));
    }

    /// (v365) « Que l'un puisse se transformer en l'autre » : une lumière change de sorte en
    /// gardant sa portée et tout le reste ; l'angle du faisceau va de 1 à 360°, 360 : une
    /// lumière ponctuelle ; au-delà de 179°, plus de gobo ; la boule de lumière vaut pour les
    /// deux. Le texte du fichier ne change pas pour les lumières d'avant.
    #[test]
    fn a_light_turns_into_the_other_kind_and_keeps_the_rest() {
        let before = PlacedLight::default().to_text();
        let mut l = PlacedLight {
            kind: Kind::Spot,
            angle: 64.0,
            edge: 12.0,
            range: 23.0,
            radius: 6.0,
            intensity: 8.0,
            color: [0.4, 0.0, 1.0],
            gobo: "x".into(),
            ball: 1.5,
            ..Default::default()
        };
        assert_eq!((l.beam_angle(), l.reach(), l.takes_gobo()), (64.0, 23.0, true));
        // Projecteur → ponctuelle : la même portée, tout autour, plus de gobo.
        let was = l.clone();
        l.set_kind(Kind::Point);
        assert_eq!((l.kind, l.beam_angle(), l.reach()), (Kind::Point, ANGLE_ALL, 23.0));
        assert!(!l.takes_gobo() && l.to_dyn(Some(4)).gobo.is_none());
        assert_eq!((l.intensity, l.color, l.ball, l.edge), (was.intensity, was.color, was.ball, was.edge));
        // … et retour : le même projecteur, son faisceau retrouvé (seul le rayon gardé de
        // côté pour sa forme ponctuelle a suivi la portée).
        l.set_kind(Kind::Spot);
        assert_eq!(l.radius, 23.0);
        l.radius = was.radius;
        assert_eq!(l, was);
        // Par l'angle : 360° fait une ponctuelle, moins un projecteur de cet angle.
        l.set_beam_angle(360.0);
        assert_eq!((l.kind, l.angle, l.reach()), (Kind::Point, 64.0, 23.0));
        l.set_reach(40.0);
        l.set_beam_angle(200.0);
        assert_eq!((l.kind, l.angle, l.reach()), (Kind::Spot, 200.0, 40.0));
        let d = l.to_dyn(Some(4));
        assert_eq!((d.kind, d.outer_deg, d.inner_deg, d.range), (DynKind::Spot, 200.0, 188.0, 40.0));
        assert!(d.gobo.is_none(), "pas de gobo au-delà de 179°");
        l.set_beam_angle(179.0);
        assert_eq!(l.to_dyn(Some(4)).gobo, Some(4));
        // Les bornes : un faisceau de 1 à 359°, la même portée au plus pour les deux sortes.
        l.angle = 500.0;
        l.radius = 500.0;
        l.range = 500.0;
        l.sanitize();
        assert_eq!((l.angle, l.radius, l.range), (ANGLE_MAX, REACH_MAX, REACH_MAX));
        // Ses rayons : la loi de sa sorte tant qu'on n'y touche pas, puis celle qu'on règle,
        // gardée d'une sorte à l'autre, bornée.
        assert_eq!((l.beam_fade_shown(), l.to_dyn(None).beam_fade), (0.0, None));
        l.set_kind(Kind::Point);
        assert_eq!(l.beam_fade_shown(), 1.0);
        l.beam_fade = Some(7.0);
        l.sanitize();
        l.set_kind(Kind::Spot);
        assert_eq!((l.beam_fade_shown(), l.to_dyn(None).beam_fade), (1.0, Some(1.0)));
        assert!(l.to_text().contains("\"rayons_pres_source\":1.0"), "{}", l.to_text());
        let back = PlacedLight::from_text(l.to_text().as_bytes()).unwrap();
        assert_eq!(back.beam_fade, Some(1.0));
        // Le fichier d'une lumière d'avant : le même texte.
        assert_eq!(PlacedLight::default().to_text(), before);
        assert!(!before.contains("boule") && !before.contains("rayons_pres_source"));
    }

    /// (v258) Le fondu des bords de la boule de lumière : gardé avec la lumière, ramené entre
    /// 0 et 1, pas écrit à 0 (les lumières d'avant gardent le même texte, et la carte la même
    /// signature).
    #[test]
    fn the_ball_edge_fade_is_kept_bounded_and_unwritten_at_zero() {
        let mut l = PlacedLight::default();
        assert!(!l.to_text().contains("boule"), "{}", l.to_text());
        l.ball = 1.25;
        l.ball_edge = 0.4;
        let text = l.to_text();
        assert!(text.contains("\"bords_boule\":0.4"), "{text}");
        assert_eq!(PlacedLight::from_text(text.as_bytes()), Some(l.clone()));
        let high = text.replace("\"bords_boule\":0.4", "\"bords_boule\":7.5");
        assert_eq!(PlacedLight::from_text(high.as_bytes()).unwrap().ball_edge, 1.0);
        let low = text.replace("\"bords_boule\":0.4", "\"bords_boule\":-2");
        assert_eq!(PlacedLight::from_text(low.as_bytes()).unwrap().ball_edge, 0.0);
    }

    #[test]
    fn builtin_gobos_have_light_and_shadow() {
        for (k, name) in BUILTIN.iter().enumerate() {
            let g = builtin_gobo(k);
            assert_eq!(g.luma.len(), (g.width * g.height) as usize);
            let lit = g.luma.iter().filter(|&&v| v > 128).count() as f32 / g.luma.len() as f32;
            assert!((0.05..0.95).contains(&lit), "{name} : {lit} de lumière");
        }
    }

    #[test]
    fn auto_lights_skip_buried_blocks_and_merge_lava_lakes() {
        use minelib_world::{BlockId, ChunkPos};
        let _ = BlockId::AIR;
        let mut w = World::new(0);
        for cz in -2..=2 {
            for cx in -2..=2 {
                w.ensure_chunk(ChunkPos { x: cx, z: cz });
            }
        }
        let glow = minelib_world::registry::registry()
            .by_key("glowstone")
            .unwrap();
        let stone = BlockId::STONE;
        // Un bloc lumineux enterré dans la pierre, un autre à l'air libre.
        let y = 120;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    w.set(10 + dx, y + dy, 10 + dz, stone);
                }
            }
        }
        w.set(10, y, 10, glow);
        w.set(-10, y, 4, glow);
        let cam = Vec3::new(0.0, y as f32, 0.0);
        let (v, found) = scan_auto(&w, cam, 40.0, true);
        assert_eq!(found, 2);
        assert_eq!(v.len(), 1, "le bloc enterré ne compte pas");
        assert!(v[0].pos.distance(Vec3::new(-9.5, y as f32 + 0.5, 4.5)) < 1e-4);
        assert!(v[0].inside);
        let (all, _) = scan_auto(&w, cam, 40.0, false);
        assert_eq!(all.len(), 2, "sans tri, tous");
        // Un amas de 8 blocs dans un même cube de 4 : une seule lumière, au milieu.
        let mut w2 = World::new(0);
        w2.ensure_chunk(ChunkPos { x: 0, z: 0 });
        for x in 4..6 {
            for z in 4..6 {
                for yy in y..y + 2 {
                    w2.set(x, yy, z, glow);
                }
            }
        }
        let (m, found) = scan_auto(&w2, Vec3::new(8.0, y as f32, 8.0), 40.0, false);
        assert_eq!(found, 8);
        assert_eq!(m.len(), 1);
        assert!(m[0].pos.distance(Vec3::new(5.0, y as f32 + 1.0, 5.0)) < 1e-4);
        assert!(m[0].radius > 12.0 && !m[0].inside);
    }

    /// (v201) Torches en lumières ponctuelles (réglage vidéo) : les lumières automatiques
    /// s'allument sans l'éditeur, pas plus que l'atlas des ombres n'en tient (les murs
    /// arrêtent leur lumière), et la lumière des blocs laisse la place jusqu'à la dernière.
    #[test]
    fn point_torches_replace_the_block_light_around_the_camera() {
        use minelib_world::ChunkPos;
        let root = std::env::temp_dir().join(format!("minelib-ponctuelles-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut w = World::new(0);
        for cz in -1..=1 {
            for cx in -7..=7 {
                w.ensure_chunk(ChunkPos { x: cx, z: cz });
            }
        }
        // Un bloc lumineux tous les 4 blocs sur une ligne (chacun sa lumière).
        let glow = minelib_world::registry::registry()
            .by_key("glowstone")
            .unwrap();
        let y = 120;
        for x in (-96..=96).step_by(4) {
            w.set(x, y, 0, glow);
        }
        let cam = Vec3::new(0.5, y as f32 + 0.5, 0.5);
        let mut l = Lights::load(&root, &root);
        // (v215) Réglages de l'essai fixés (les valeurs par défaut sont devenues celles de
        // Viendax : qualité Basse, recherche à 50 blocs).
        l.settings.render.shadow_quality = 1;
        l.settings.auto_radius = 48;
        l.update(0.1, &w, cam, true);
        assert!(
            l.frame_lights().is_empty() && l.torch_swap().is_none(),
            "désactivé"
        );
        l.point_torches = true;
        l.update(0.1, &w, cam, true);
        // Qualité Moyenne : 256 cases, de la place pour les 23 à moins de 48 blocs.
        assert_eq!(l.frame_lights().len(), 23);
        let (c, r) = l.torch_swap().unwrap();
        assert!(c.distance(cam) < 1e-4 && r == l.settings.auto_radius as f32);
        // Qualité Ultra : 64 cases, 9 lumières ; la lumière des blocs revient après la
        // dernière (à 16 blocs).
        l.settings.render.shadow_quality = 3;
        assert_eq!(l.frame_lights().len(), 9);
        let (_, r) = l.torch_swap().unwrap();
        assert!((r - 16.0).abs() < 1e-4, "{r}");
        // Hors des lumières (partie FPS) : plus rien, la lumière des blocs partout.
        l.update(0.1, &w, cam, false);
        assert!(l.frame_lights().is_empty() && l.torch_swap().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (v365) « Tes changements doivent affecter aussi toutes les lumières du jeu quand
    /// l'option torches ponctuelles est activée » : la lumière d'une torche ou d'un bloc
    /// lumineux est une lumière ponctuelle de l'éditeur, faite par le même chemin
    /// (`auto_model`, `PlacedLight::to_dyn`). Sans toucher aux réglages : la même qu'avant ;
    /// réglée dans l'onglet Auto : ses rayons, sa boule de lumière, la douceur de ses ombres,
    /// pour toutes ; la torche tenue suit (sans la boule).
    #[test]
    fn the_lights_of_the_game_are_point_lights_of_the_editor() {
        use minelib_world::ChunkPos;
        let root = std::env::temp_dir().join(format!("minelib-modele-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut w = World::new(0);
        for cx in -2..=2 {
            w.ensure_chunk(ChunkPos { x: cx, z: 0 });
        }
        let glow = minelib_world::registry::registry().by_key("glowstone").unwrap();
        for x in [-8, 0, 8] {
            w.set(x, 120, 0, glow);
        }
        let cam = Vec3::new(0.5, 120.5, 0.5);
        let mut l = Lights::load(&root, &root);
        l.settings.render.shadow_quality = 1;
        l.point_torches = true;
        l.update(0.1, &w, cam, true);
        let before = l.frame_lights();
        assert_eq!(before.len(), 3);
        assert!(l.balls().is_empty());
        for (d, a) in before.iter().zip(&l.auto) {
            // Ce que la v364 construisait à la main.
            assert_eq!(d.kind, DynKind::Point);
            assert_eq!(d.id, auto_id(a.pos));
            assert_eq!(d.pos, a.pos.to_array());
            assert_eq!(d.color, a.rgb.map(|v| (v as f32 / 255.0).powf(2.2)));
            assert_eq!(d.intensity, 1.2 * a.strength * l.settings.auto_intensity);
            assert_eq!(d.range, a.radius * l.settings.auto_reach);
            assert_eq!((d.shadows, d.inside_block, d.owner), (true, a.inside, 0));
            assert_eq!((d.beam, d.bulb, d.gobo), (0.0, 0.0, None));
            let base = DynLight::default();
            assert_eq!((d.density, d.anisotropy, d.dir), (base.density, base.anisotropy, base.dir));
            assert!(!d.entities_only && !d.blocks_only);
            // La loi des rayons d'une lumière ponctuelle.
            assert_eq!(d.beam_fade, Some(1.0));
        }
        let held = held_torch(cam, [255, 160, 60], &l.settings);
        assert_eq!((held.kind, held.beam, held.bulb), (DynKind::Point, 0.0, 0.0));
        assert_eq!((held.intensity, held.range, held.shadows), (1.2, 10.0, true));
        assert_eq!((held.id, held.owner), (HELD_TORCH_ID, crate::flashlight::NEAR_FLAME));
        assert_eq!(held.pos, cam.to_array());
        // Réglées : pour toutes, comme une lumière ponctuelle de l'éditeur.
        l.settings.auto_volumetric = true;
        l.settings.auto_beam = 2.5;
        l.settings.auto_beam_fade = 0.25;
        l.settings.auto_ball = 0.6;
        l.settings.auto_ball_edge = 0.4;
        l.settings.auto_bulb = 0.3;
        let model = l.settings.auto_model();
        assert_eq!((model.kind, model.beam_fade_shown(), model.ball), (Kind::Point, 0.25, 0.6));
        let after = l.frame_lights();
        for (d, b) in after.iter().zip(&before) {
            assert_eq!((d.beam, d.beam_fade, d.bulb), (2.5, Some(0.25), 0.3));
            assert_eq!((d.pos, d.color, d.intensity, d.range), (b.pos, b.color, b.intensity, b.range));
        }
        let balls = l.balls();
        assert_eq!(balls.len(), 3);
        for (b, a) in balls.iter().zip(&l.auto) {
            assert_eq!((b.at, b.radius, b.edge), (a.pos.to_array(), 0.6, 0.4));
        }
        let held = held_torch(cam, [255, 160, 60], &l.settings);
        assert_eq!((held.beam, held.beam_fade, held.bulb), (2.5, Some(0.25), 0.3));
        // Gardés avec les réglages.
        let back = LightSettings::parse(&l.settings.to_text());
        assert_eq!(back, l.settings);
        // Hors des lumières : plus de boules non plus.
        l.update(0.1, &w, cam, false);
        assert!(l.balls().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
