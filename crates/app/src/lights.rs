//! Lumières placées par le joueur (éditeur de lumières, touche L) : lumières ponctuelles et
//! projecteurs, enregistrées avec chaque monde (`lumieres.json` dans son dossier), réglages
//! généraux (`.minelib/lumieres.txt`) et lumières automatiques sur les blocs lumineux.
//!
//! (v367) « Enlève le gobo » : plus de motif projeté par un projecteur (ni onglet, ni dossier
//! `.minelib/gobos` relu, ni image envoyée à la carte graphique). Les champs `gobo…` d'une
//! lumière restent dans le fichier, lus et écrits tels quels mais sans effet : le texte d'une
//! lumière d'avant ne change pas (ni la signature d'une carte), et un jeu d'avant les lit
//! encore.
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
use minelib_render::{DynKind, DynLight, DynSettings};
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
/// Lumières placées au plus dans un monde. (v224) 1024 (192 avant) : seules les plus
/// proches sont chargées (`LOADED_MAX`, à `LOADED_DIST` blocs au plus).
pub const MAX_PLACED: usize = 1024;
/// (v224) Lumières placées chargées au plus (allumées, listées dans l'éditeur) : les plus
/// proches de la caméra.
pub const LOADED_MAX: usize = 192;
/// (v224) Une lumière est chargée si son chunk l'est et si sa portée arrive à moins de cette
/// distance (blocs) de la caméra (plus loin, ni elle ni ses rayons ne se voient).
pub const LOADED_DIST: f32 = 192.0;
/// (v488) Le relevé des lumières chargées est refait au moins toutes les tant de secondes : une
/// lumière dont le chunk n'était pas encore chargé au relevé (le monde qui arrive, une
/// téléportation) restait éteinte tant que la caméra n'avait pas bougé de 4 blocs — vu en
/// essai : un projecteur à 37 blocs d'une caméra immobile ne s'allumait jamais.
const LOADED_EVERY: f32 = 0.5;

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

impl Ball {
    /// (v411) Le segment lumineux qui la dessine (`BOLT_BALL` : l'éclat de la source, dessiné
    /// comme un éclair, par-dessus l'image, caché par ce qui est devant) ; le même pour les
    /// lumières de l'éditeur et les lyres (`machines::LyreLight::projector`).
    pub fn bolt(&self) -> minelib_render::BoltSeg {
        minelib_render::BoltSeg {
            a: [self.at[0], self.at[1], self.at[2], minelib_render::BOLT_BALL],
            b: [self.at[0], self.at[1], self.at[2], minelib_render::BOLT_BALL],
            color: self.color,
            force_a: self.force,
            // (v258) Pour une boule : le fondu de ses bords (`BOLT_BALL`).
            force_b: self.edge,
            width_a: self.radius,
            width_b: self.radius,
            screen: 0.0,
        }
    }
}

/// Sorte de lumière.
///
/// (v365) Une seule lumière, deux réglages de départ. Les deux sortes passent par le même
/// calcul (même fenêtre de portée, même éclairage des surfaces, mêmes ombres, mêmes rayons) ;
/// un projecteur a en plus un faisceau (un angle, un bord doux), une lumière ponctuelle est
/// le même faisceau ouvert à 360°. L'une devient l'autre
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
    /// (v367) Plus utilisés (« enlève le gobo ») : l'ancien motif d'un projecteur, sa
    /// rotation, son échelle, inversé. Gardés dans le fichier tels quels (voir l'en-tête).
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

    /// Angle intérieur du cône (pleine lumière) : l'angle moins la douceur du bord.
    pub fn inner_angle(&self) -> f32 {
        (self.angle - self.edge).max(1.0).min(self.angle)
    }

    /// (v251) Sa boule de lumière, si elle en a une (`ball`) : à sa place, de sa couleur, d'une
    /// force selon son intensité. (v411) La même pour une lyre (`machines::LyreLight::projector`).
    pub fn ball(&self) -> Option<Ball> {
        (self.ball > 0.0).then(|| Ball {
            at: self.pos().to_array(),
            radius: self.ball,
            color: self.color.map(|c| c.powf(2.2)),
            force: (0.6 + 0.2 * self.intensity).min(2.0),
            edge: self.ball_edge,
        })
    }

    /// Lumière pour le rendu. (v367) Sans gobo. (v411) La même pour une lyre
    /// (`machines::LyreLight::projector`).
    pub fn to_dyn(&self) -> DynLight {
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
            ..Default::default()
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
        // (v496) Pas un réglage : le cran d'économie que prend le jeu (`lissage.rs` du rendu).
        economy: 0,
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

/// (v378) Un bloc lumineux et sa boule de lumière (`Lights::balls`) : lui-même pour une
/// lumière seule, chacun des blocs réunis pour une lumière qui en réunit plusieurs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub pos: Vec3,
    pub rgb: [u8; 3],
    pub strength: f32,
    /// Rang de sa lumière dans `AutoScan::lights`.
    pub light: usize,
}

/// (v378) Ce que rend une recherche des lumières du jeu (`AutoScanner::scan`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutoScan {
    /// Les lumières, de la plus proche à la plus lointaine.
    pub lights: Vec<AutoLight>,
    /// Les blocs lumineux de ces lumières, dans leur ordre.
    pub glows: Vec<Glow>,
    /// Pour chaque lumière : elle est dans un endroit plein de lumières (`MERGE_DENSE`).
    pub crowded: Vec<bool>,
    /// Blocs lumineux trouvés.
    pub found: usize,
    /// Lumières avant de réunir celles des endroits qui en sont pleins (`MERGE_DENSE`).
    pub single: usize,
}

/// (v378) Côté (blocs) des cubes du monde où les lumières d'un endroit qui en est plein sont
/// réunies (voir `AutoScanner::scan`).
pub const MERGE_CELL: i32 = 8;
/// (v378) Un endroit est plein de lumières quand il y en a au moins autant dans son cube de
/// `MERGE_CELL` blocs et ses 26 voisins (24 blocs de côté) : là, chaque point serait à portée
/// d'une douzaine de lumières et plus.
pub const MERGE_DENSE: usize = 40;
/// (v378) Force d'une lumière qui en réunit d'autres : la somme des leurs, jusque-là.
pub const MERGE_STRENGTH_MAX: f32 = 16.0;
/// (v380) Temps de calcul (au plus, à chaque recherche) des cubes dont les lumières sont à
/// réunir de nouveau (`AutoScanner::scan`) ; les autres attendent la recherche suivante.
pub const SCAN_BUDGET: std::time::Duration = std::time::Duration::from_micros(1500);

/// (v380) Les lumières d'un cube (`MERGE_CELL`), réunies, gardées d'une recherche à l'autre
/// tant que rien n'a changé : ni ses blocs lumineux, ni les blocs autour (les murs qui les
/// séparent), ni sa densité.
struct MergedCell {
    /// Empreinte de ses blocs lumineux (places, couleurs, forces).
    members: u64,
    /// Et des chunks autour de lui (`Chunk::rev`), de sa densité.
    key: u64,
    /// Dernière recherche où il a servi.
    seen: u32,
    out: Vec<(AutoLight, Vec<AutoLight>)>,
}

/// (v378) Recherche des lumières du jeu autour de la caméra (`scan`), avec ce qu'elle garde
/// d'une fois à l'autre : les cubes dont les lumières sont réunies.
#[derive(Default)]
pub struct AutoScanner {
    cells: HashMap<[i32; 3], MergedCell>,
    scans: u32,
}

/// Le cube de `MERGE_CELL` blocs où est `p`.
fn merge_cell_of(p: Vec3) -> [i32; 3] {
    let c = p.floor().as_ivec3();
    [
        c.x.div_euclid(MERGE_CELL),
        c.y.div_euclid(MERGE_CELL),
        c.z.div_euclid(MERGE_CELL),
    ]
}

/// (v378) Ce bloc peut-il séparer deux endroits (pour réunir des lumières, `clear_path`) ? Un
/// bloc plein ; un cube à trous (feuillage) ; une dalle, une trappe, un panneau, un escalier ;
/// une boîte qui tient presque toute la case dans deux directions au moins (un tapis, un
/// coffre). Pas le verre (la lumière le traverse), ni ce qu'on traverse soi-même (lichen,
/// lianes), ni une clôture, une plante, une lanterne, une bougie. Prudent : la forme exacte du bloc n'est pas suivie ; au pire, deux lumières
/// qu'on aurait pu réunir gardent chacune la leur. (Un plafond de dalles ou de trappes sépare
/// bien deux étages : sans cela, une lumière de l'étage du dessus prenait celles de la pièce
/// du dessous, qui restait dans le noir.)
fn stops_light(def: &minelib_world::registry::BlockDef) -> bool {
    use minelib_world::registry::Shape;
    if def.full {
        return true;
    }
    // (Ni ce qu'on traverse : lichen, lianes.)
    if def.translucent || !def.solid {
        return false;
    }
    match def.shape {
        Shape::Cube | Shape::Panel { .. } | Shape::Stairs { .. } => true,
        Shape::Box { min, max } => {
            (0..3)
                .filter(|&k| max[k].saturating_sub(min[k]) >= 12)
                .count()
                >= 2
        }
        _ => false,
    }
}

/// (v378) La lumière va-t-elle tout droit de `a` à `b` ? Les blocs qui peuvent séparer deux
/// endroits l'arrêtent (`stops_light`), pas ceux où sont `a` et `b` (un bloc lumineux plein).
fn clear_path(world: &World, a: Vec3, b: Vec3) -> bool {
    let to = b - a;
    let len = to.length();
    if len < 1e-4 {
        return true;
    }
    let d = to / len;
    let start = a.floor().as_ivec3();
    let end = b.floor().as_ivec3();
    let mut cell = start;
    let step = glam::IVec3::new(
        if d.x > 0.0 { 1 } else { -1 },
        if d.y > 0.0 { 1 } else { -1 },
        if d.z > 0.0 { 1 } else { -1 },
    );
    let axis_t = |k: usize| {
        if d[k].abs() < 1e-6 {
            (f32::MAX, f32::MAX)
        } else {
            let edge = if d[k] > 0.0 { cell[k] as f32 + 1.0 } else { cell[k] as f32 };
            ((edge - a[k]) / d[k], 1.0 / d[k].abs())
        }
    };
    let (mut tx, dx) = axis_t(0);
    let (mut ty, dy) = axis_t(1);
    let (mut tz, dz) = axis_t(2);
    // Au plus trois cases par bloc parcouru.
    for _ in 0..(len as usize * 3 + 4) {
        let t = if tx <= ty && tx <= tz {
            cell.x += step.x;
            let t = tx;
            tx += dx;
            t
        } else if ty <= tz {
            cell.y += step.y;
            let t = ty;
            ty += dy;
            t
        } else {
            cell.z += step.z;
            let t = tz;
            tz += dz;
            t
        };
        if t >= len || cell == end {
            return true;
        }
        if stops_light(world.get(cell.x, cell.y, cell.z).def()) {
            return false;
        }
    }
    true
}

/// (v378) `m` éclaire-t-elle le même endroit que `seed` (on peut alors les réunir en `seed`) ?
/// La lumière va tout droit de l'une à l'autre, et de `seed` aux abords de `m` (à un bloc et
/// quart d'elle dans les six directions, là où rien ne l'arrête) : aux deux tiers
/// au moins. Une lumière vue par une porte, dans la pièce d'à côté, garde la sienne.
fn same_space(world: &World, seed: &AutoLight, m: &AutoLight) -> bool {
    if !clear_path(world, seed.pos, m.pos) {
        return false;
    }
    let (mut free, mut seen) = (0, 0);
    for d in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
        let q = m.pos + d * 1.25;
        let c = q.floor().as_ivec3();
        if stops_light(world.get(c.x, c.y, c.z).def()) {
            continue;
        }
        free += 1;
        if clear_path(world, seed.pos, q) {
            seen += 1;
        }
    }
    seen * 3 >= free * 2
}

/// (v378) Une lumière pour celles de `group` (la première : celle où elle est posée) : à sa
/// place, de la somme de leurs forces (`MERGE_STRENGTH_MAX` au plus) et de leurs couleurs
/// mêlées selon leur force, un peu plus large qu'elles (un quart de l'écart de la plus
/// éloignée). Une seule : elle-même.
fn fuse(group: &[AutoLight]) -> AutoLight {
    let seed = group[0];
    if group.len() == 1 {
        return seed;
    }
    let mut lin = Vec3::ZERO;
    let (mut strength, mut radius, mut spread) = (0.0f32, 0.0f32, 0.0f32);
    for m in group {
        lin += Vec3::from(m.rgb.map(|v| (v as f32 / 255.0).powf(2.2))) * m.strength;
        strength += m.strength;
        radius = radius.max(m.radius);
        spread = spread.max(m.pos.distance(seed.pos));
    }
    let top = lin.max_element().max(1e-6);
    AutoLight {
        rgb: (lin / top)
            .to_array()
            .map(|v| (v.powf(1.0 / 2.2) * 255.0).round().clamp(0.0, 255.0) as u8),
        strength: strength.min(MERGE_STRENGTH_MAX),
        radius: radius + 0.25 * spread,
        ..seed
    }
}

/// (v378) Les lumières `members` d'un cube plein de lumières, réunies : celle qui est le plus
/// près de leur milieu prend avec elle toutes celles qui éclairent le même endroit qu'elle
/// (`same_space`) ; de même pour celles qui restent, jusqu'à la dernière. Chaque lumière
/// rendue avec celles qu'elle réunit (elle d'abord).
fn merge_cell(world: &World, members: &[AutoLight]) -> Vec<(AutoLight, Vec<AutoLight>)> {
    let mut rest = members.to_vec();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let mid = rest.iter().map(|m| m.pos).sum::<Vec3>() / rest.len() as f32;
        let mut si = 0;
        for (i, m) in rest.iter().enumerate() {
            if m.pos.distance_squared(mid) < rest[si].pos.distance_squared(mid) - 1e-6 {
                si = i;
            }
        }
        let seed = rest.remove(si);
        let (mut group, mut others) = (vec![seed], Vec::new());
        for m in rest {
            if same_space(world, &seed, &m) {
                group.push(m);
            } else {
                others.push(m);
            }
        }
        out.push((fuse(&group), group));
        rest = others;
    }
    out
}

/// (v378) Deux blocs lumineux se touchent : leurs lumières à un bloc et demi au plus (deux
/// cases voisines par une face ou une arête).
pub const TOUCH: f32 = 1.5;
/// (v378) Une lumière qui réunit des blocs lumineux qui se touchent ne va pas plus loin de la
/// sienne (une longue rangée de lampes en donne une tous les quelques blocs).
pub const TOUCH_SPAN: f32 = 2.5;

/// (v378) Des blocs lumineux qui se touchent (`TOUCH`), de proche en proche, sans rien entre
/// eux : une seule lumière, de la somme de leurs forces (`fuse`), à la place de celui qui est
/// le plus près de leur milieu ; aucun à plus de `TOUCH_SPAN` du premier de la suite. Deux bougies sur des blocs voisins, une
/// rangée de lampes collées : avant, autant de lumières au même endroit, toutes calculées à
/// chaque pixel qu'elles éclairent. `fixtures` : triées ; chaque lumière rendue avec les blocs
/// lumineux qu'elle réunit (le sien d'abord).
fn merge_touching(world: &World, fixtures: &[AutoLight]) -> Vec<(AutoLight, Vec<AutoLight>)> {
    // Par case de 2 blocs : les voisines à moins de `TOUCH` sont dans les 27 cases autour.
    let cell = |p: Vec3| (p * 0.5).floor().as_ivec3().to_array();
    let mut grid: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    for (i, f) in fixtures.iter().enumerate() {
        grid.entry(cell(f.pos)).or_default().push(i);
    }
    let mut taken = vec![false; fixtures.len()];
    let mut out = Vec::with_capacity(fixtures.len());
    for i in 0..fixtures.len() {
        if taken[i] {
            continue;
        }
        taken[i] = true;
        let seed = fixtures[i];
        let mut group = vec![i];
        let mut k = 0;
        while k < group.len() {
            let at = fixtures[group[k]];
            let c = cell(at.pos);
            let mut next = Vec::new();
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        if let Some(v) = grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
                            next.extend(v.iter().copied().filter(|&j| {
                                !taken[j]
                                    && fixtures[j].pos.distance(at.pos) <= TOUCH
                                    && fixtures[j].pos.distance(seed.pos) <= TOUCH_SPAN
                                    && clear_path(world, at.pos, fixtures[j].pos)
                            }));
                        }
                    }
                }
            }
            // (Le même ordre quel que soit celui des cases.)
            next.sort_unstable();
            for j in next {
                taken[j] = true;
                group.push(j);
            }
            k += 1;
        }
        let mut members: Vec<AutoLight> = group.iter().map(|&j| fixtures[j]).collect();
        // À la place de celui qui est le plus près de leur milieu.
        let mid = members.iter().map(|m| m.pos).sum::<Vec3>() / members.len() as f32;
        let mut best = 0;
        for (k, m) in members.iter().enumerate() {
            if m.pos.distance_squared(mid) < members[best].pos.distance_squared(mid) - 1e-6 {
                best = k;
            }
        }
        members.swap(0, best);
        out.push((fuse(&members), members));
    }
    out
}

/// Empreinte des lumières d'un cube (places, couleurs, forces).
fn members_sig(members: &[AutoLight]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |v: u32| h = (h ^ v as u64).wrapping_mul(0x0100_0000_01b3);
    for m in members {
        for v in m.pos.to_array() {
            eat(v.to_bits());
        }
        eat(u32::from_le_bytes([m.rgb[0], m.rgb[1], m.rgb[2], m.inside as u8]));
        eat(m.strength.to_bits());
        eat(m.radius.to_bits());
    }
    h
}

/// Blocs lumineux autour de `cam` (dans `radius` blocs) : torches (à leur flamme) et blocs
/// lumineux (au centre). Les blocs pleins entourés d'autres blocs pleins ne se voient pas
/// (`culling`) ; un amas de blocs pleins de même couleur (lave, pierre lumineuse) donne une
/// seule lumière par cube de 4 blocs. Triés du plus proche au plus loin. Renvoie aussi le
/// nombre de blocs lumineux trouvés. (Sans rien garder d'une recherche à l'autre : voir
/// `AutoScanner::scan`.)
#[cfg(test)]
pub fn scan_auto(world: &World, cam: Vec3, radius: f32, culling: bool) -> (Vec<AutoLight>, usize) {
    let s = AutoScanner::default().scan(world, cam, radius, culling);
    (s.lights, s.found)
}

impl AutoScanner {
    /// Les lumières du jeu autour de `cam` (voir `scan_auto`).
    ///
    /// (v378) « Les lumières ponctuelles, je veux qu'elles chargent de plus loin : je rentre
    /// dans une pièce, elle n'est pas totalement éclairée » ; « 200 FPS avec les lumières
    /// ponctuelles ». Sur une carte comme Nuke, il y a 640 lumières à moins de 50 blocs (60 à
    /// moins de 12) : chaque point est à portée d'une trentaine, que la carte calcule toutes,
    /// et la place ne suffisait que pour les 41 plus proches (10 blocs). Là où un endroit est
    /// plein de lumières (`MERGE_DENSE`), celles d'un même cube de `MERGE_CELL` blocs qui
    /// éclairent le même endroit sont réunies en une seule, de la somme de leurs forces
    /// (`merge_cell`) : le même éclairage, de trois à quatre fois moins de lumières à calculer
    /// par point, et de la place pour celles de toute la pièce. Les cubes sont ceux du monde,
    /// pas ceux de la caméra : rien ne change quand on se déplace. Ailleurs (quelques torches
    /// dans une pièce), chaque bloc lumineux garde sa lumière, comme avant.
    ///
    /// (v378) Un amas de blocs lumineux pleins qui se touchent (un plafonnier de deux blocs) :
    /// sa lumière est dans celui de ses blocs qui est le plus près de son milieu (`inside`).
    /// Avant, elle était à leur milieu : le plus souvent dans un de ses blocs, qui l'arrêtait
    /// tout entière ; ces amas n'éclairaient rien.
    ///
    /// (v380) « Pour mes FPS sur Nuke, je ne suis pas encore à 150 au minimum » : chaque
    /// recherche (quatre par seconde) réunissait de nouveau les lumières des cubes qui avaient
    /// changé, et ils changeaient sans cesse : les blocs lumineux comptés étaient ceux de la
    /// sphère autour de la caméra, qui bouge avec elle. Ses journaux : 23 à 29 ms pour une
    /// recherche en arrivant sur Nuke, des à-coups quatre fois par seconde ensuite. Les cubes
    /// sont maintenant pris entiers (et leurs voisins, pour la densité) : ce qu'on en tire ne
    /// dépend plus que de leurs blocs. Gardé tant que ni leurs blocs lumineux, ni les chunks
    /// autour (`Chunk::rev` : un mur posé), ni leur densité ne changent ; à refaire, dans la
    /// limite de `SCAN_BUDGET` par recherche (la suite à la suivante : en attendant, la
    /// réunion d'avant si ses blocs lumineux sont les mêmes, sinon chacun sa lumière).
    pub fn scan(&mut self, world: &World, cam: Vec3, radius: f32, culling: bool) -> AutoScan {
        self.scan_within(world, cam, radius, culling, SCAN_BUDGET)
    }

    /// `scan`, avec ce temps de calcul au plus pour les cubes à réunir de nouveau.
    pub fn scan_within(
        &mut self,
        world: &World,
        cam: Vec3,
        radius: f32,
        culling: bool,
        budget: std::time::Duration,
    ) -> AutoScan {
        use minelib_world::{ChunkPos, CHUNK_SIZE};
        let started = std::time::Instant::now();
        self.scans = self.scans.wrapping_add(1);
        // Diagonale d'un cube : un cube qui a un bloc lumineux dans la sphère a tous les siens
        // à moins de `radius + diag` ; ses voisins (sa densité), à moins de `radius + 2 diag`.
        let diag = MERGE_CELL as f32 * 3f32.sqrt();
        let wide = radius + 2.0 * diag + 1.0;
        let mut fixtures = Vec::new();
        let mut found = 0;
        let near = |p: Vec3| p.distance_squared(cam) < radius * radius;
        let taken = |p: Vec3| p.distance_squared(cam) < wide * wide;
        let mut seen = std::collections::HashSet::new();
        for (p, t) in world.torches() {
            let id = world.get(p[0], p[1], p[2]);
            let pos = Vec3::from(crate::session::flame_center(id, p));
            if !taken(pos) {
                continue;
            }
            seen.insert(p);
            found += near(pos) as usize;
            let c = world.torch_color(&t);
            let m = c.iter().copied().max().unwrap_or(1).max(1) as u32;
            fixtures.push(AutoLight {
                pos,
                rgb: c.map(|v| (v as u32 * 255 / m) as u8),
                strength: 1.0,
                radius: 10.0,
                inside: false,
            });
        }
        // Amas : (cube de 4, couleur) → ses blocs.
        let mut clusters: HashMap<([i32; 3], [u8; 3]), Vec<[i32; 3]>> = HashMap::new();
        let r = (wide as i32 + CHUNK_SIZE as i32 - 1) / CHUNK_SIZE as i32;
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
                    if !taken(pos) {
                        continue;
                    }
                    found += near(pos) as usize;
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
                        clusters.entry((cell, norm)).or_default().push(p);
                    } else {
                        fixtures.push(AutoLight {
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
        let center = |p: &[i32; 3]| Vec3::new(p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5);
        for ((_, rgb), mut blocks) in clusters {
            // (L'ordre des blocs ne dépend pas de celui des chunks.)
            blocks.sort_unstable();
            let n = blocks.len();
            let mid = blocks.iter().map(center).sum::<Vec3>() / n as f32;
            // (v378) Dans celui de ses blocs qui est le plus près de son milieu.
            let mut best = center(&blocks[0]);
            for b in &blocks[1..] {
                let c = center(b);
                if c.distance_squared(mid) < best.distance_squared(mid) - 1e-6 {
                    best = c;
                }
            }
            // Plusieurs blocs : une seule lumière un peu plus forte et plus large.
            fixtures.push(AutoLight {
                pos: best,
                rgb,
                strength: (1.0 + 0.1 * (n.min(8) as f32 - 1.0)).min(1.6),
                radius: 12.0 + if n > 1 { 3.0 } else { 0.0 },
                inside: true,
            });
        }
        // Le même ordre quels que soient les chunks et la caméra.
        fixtures.sort_by(|a, b| {
            a.pos
                .x
                .total_cmp(&b.pos.x)
                .then(a.pos.y.total_cmp(&b.pos.y))
                .then(a.pos.z.total_cmp(&b.pos.z))
        });
        let single = fixtures.iter().filter(|f| near(f.pos)).count();
        // Les blocs lumineux de chaque cube.
        let mut cubes: HashMap<[i32; 3], Vec<AutoLight>> = HashMap::new();
        for f in &fixtures {
            cubes.entry(merge_cell_of(f.pos)).or_default().push(*f);
        }
        // Les cubes qui peuvent avoir une lumière dans la sphère (les autres ne servent qu'à
        // compter les blocs lumineux autour de ceux-là) ; les plus proches d'abord : ce sont eux
        // qui passent avant quand le temps manque.
        let mut order: Vec<([i32; 3], f32)> = cubes
            .iter()
            .filter_map(|(cell, members)| {
                let d = members
                    .iter()
                    .map(|m| m.pos.distance(cam))
                    .fold(f32::MAX, f32::min);
                (d < radius + diag).then_some((*cell, d))
            })
            .collect();
        order.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let mut groups: Vec<(AutoLight, Vec<AutoLight>, bool)> = Vec::with_capacity(fixtures.len());
        let scans = self.scans;
        for (cell, _) in order {
            let members = &cubes[&cell];
            let mut around = 0;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let k = [cell[0] + dx, cell[1] + dy, cell[2] + dz];
                        around += cubes.get(&k).map_or(0, Vec::len);
                    }
                }
            }
            let crowded = around >= MERGE_DENSE;
            let sig = members_sig(members);
            let key = cell_key(world, cell, sig, crowded);
            let cached = self.cells.get_mut(&cell);
            let fresh = cached.as_ref().is_some_and(|c| c.key == key);
            if !fresh && started.elapsed() < budget {
                let out = merge_cube(world, members, crowded);
                self.cells.insert(
                    cell,
                    MergedCell {
                        members: sig,
                        key,
                        seen: scans,
                        out,
                    },
                );
            }
            match self.cells.get_mut(&cell) {
                // Calculé, ou d'avant avec les mêmes blocs lumineux (seuls des blocs autour ont
                // changé : refait à une prochaine recherche).
                Some(c) if c.members == sig => {
                    c.seen = scans;
                    groups.extend(c.out.iter().map(|(l, m)| (*l, m.clone(), crowded)));
                }
                // Pas encore calculé : chacun sa lumière, le temps de le faire.
                _ => groups.extend(members.iter().map(|m| (*m, vec![*m], crowded))),
            }
        }
        self.cells.retain(|_, c| c.seen == scans);
        groups.retain(|g| near(g.0.pos));
        groups.sort_by(|a, b| {
            a.0.pos
                .distance_squared(cam)
                .total_cmp(&b.0.pos.distance_squared(cam))
                .then(a.0.pos.x.total_cmp(&b.0.pos.x))
                .then(a.0.pos.y.total_cmp(&b.0.pos.y))
                .then(a.0.pos.z.total_cmp(&b.0.pos.z))
        });
        let mut out = AutoScan {
            found,
            single,
            ..Default::default()
        };
        for (light, members, crowded) in groups {
            let k = out.lights.len();
            out.crowded.push(crowded);
            out.glows.extend(members.iter().map(|m| Glow {
                pos: m.pos,
                rgb: m.rgb,
                strength: m.strength,
                light: k,
            }));
            out.lights.push(light);
        }
        out
    }
}

/// (v380) Ce dont dépendent les lumières réunies du cube `cell` : ses blocs lumineux (`sig`),
/// sa densité (`crowded`), et les chunks où passent les chemins de l'une à l'autre (le cube et
/// deux blocs autour : `Chunk::rev`).
fn cell_key(world: &World, cell: [i32; 3], sig: u64, crowded: bool) -> u64 {
    use minelib_world::{ChunkPos, CHUNK_SIZE};
    let mut h = sig ^ (crowded as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let (x0, z0) = (cell[0] * MERGE_CELL - 2, cell[2] * MERGE_CELL - 2);
    let (x1, z1) = (x0 + MERGE_CELL + 3, z0 + MERGE_CELL + 3);
    let cs = CHUNK_SIZE as i32;
    for cz in z0.div_euclid(cs)..=z1.div_euclid(cs) {
        for cx in x0.div_euclid(cs)..=x1.div_euclid(cs) {
            let rev = world.chunk(ChunkPos { x: cx, z: cz }).map_or(0, |c| c.rev());
            h = (h ^ rev).wrapping_mul(0x0100_0000_01b3).rotate_left(17);
        }
    }
    h
}

/// (v380) Les lumières d'un cube (`members`, triées), réunies : celles qui se touchent
/// (`merge_touching`) ; dans un endroit plein de lumières (`crowded`), aussi celles qui
/// éclairent le même endroit (`merge_cell`). Chacune avec les blocs lumineux qu'elle réunit.
fn merge_cube(world: &World, members: &[AutoLight], crowded: bool) -> Vec<(AutoLight, Vec<AutoLight>)> {
    let touching = merge_touching(world, members);
    if !crowded || touching.len() < 2 {
        return touching;
    }
    let lights: Vec<AutoLight> = touching.iter().map(|t| t.0).collect();
    merge_cell(world, &lights)
        .into_iter()
        .map(|(l, m)| {
            let blocks = m
                .iter()
                .flat_map(|x| {
                    touching
                        .iter()
                        .find(|t| t.0 == *x)
                        .map_or_else(|| vec![*x], |t| t.1.clone())
                })
                .collect();
            (l, blocks)
        })
        .collect()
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
        ..model.to_dyn()
    }
}

/// (v378) Ce qu'il reste de la sphère où la lumière des blocs laisse la place aux lumières du
/// jeu (`Lights::torch_swap`), selon la part `crowded` de ces lumières qui sont dans un endroit
/// plein de lumières : toute jusqu'à un cinquième, plus rien à partir de trois cinquièmes.
fn swap_scale_for(crowded: f32) -> f32 {
    let t = ((crowded - 0.2) / 0.4).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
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

/// (v380) Intensité, au plus, d'une lumière qui en réunit d'autres posées au même endroit
/// (`fuse_stacked`) : cinq fois le plus fort réglage d'une seule.
pub const STACK_INTENSITY_MAX: f32 = 100.0;
/// (v380) Force, au plus, d'une boule de lumière qui en réunit d'autres (trois fois la plus
/// forte d'une seule).
pub const STACK_BALL_MAX: f32 = 6.0;

/// Une place au huitième de bloc (pour reconnaître deux lumières posées au même endroit).
fn spot_key(p: Vec3) -> [i32; 3] {
    (p * 8.0).round().as_ivec3().to_array()
}

/// (v380) Ce qui fait que deux lumières posées n'en font qu'une pour le rendu : la même place
/// (`spot_key`), la même sorte, la même direction, les mêmes réglages. Pas leur couleur ni
/// leur intensité, qui s'ajoutent.
fn stack_key(l: &DynLight) -> [u32; 19] {
    let p = spot_key(Vec3::from(l.pos));
    let d = (Vec3::from(l.dir) * 256.0).round().as_ivec3();
    let flags = (l.kind == DynKind::Spot) as u32
        | (l.entities_only as u32) << 1
        | (l.blocks_only as u32) << 2
        | (l.shadows as u32) << 3
        | (l.inside_block as u32) << 4
        | (l.gobo_invert as u32) << 5
        | (l.wait_for_map as u32) << 6;
    [
        p[0] as u32,
        p[1] as u32,
        p[2] as u32,
        d.x as u32,
        d.y as u32,
        d.z as u32,
        flags,
        l.owner,
        l.range.to_bits(),
        l.outer_deg.to_bits(),
        l.inner_deg.to_bits(),
        l.bulb.to_bits(),
        l.beam.to_bits(),
        l.density.to_bits(),
        l.anisotropy.to_bits(),
        l.beam_fade.map_or(u32::MAX, f32::to_bits),
        l.gobo.unwrap_or(u32::MAX),
        l.gobo_rotation.to_bits(),
        l.gobo_scale.to_bits(),
    ]
}

/// (v380) « Analyse quand Haumax a mis 500 projecteurs au même endroit, et fais ce qu'on
/// devrait faire pour ça » (26 novembre, 3 h 06 : de 35 à 10 images par seconde en deux
/// minutes, la passe des lumières de 10 à 49 ms, les rayons jusqu'à 22 ms). Des lumières
/// posées au même endroit avec les mêmes réglages (`stack_key`) sont dessinées comme une
/// seule : la somme de leurs intensités (`STACK_INTENSITY_MAX` au plus), leurs couleurs mêlées
/// selon leur intensité, la carte d'ombre de la première. La même image qu'en les calculant
/// une à une (jusqu'au plafond), pour le prix d'une. Dans l'ordre de la première de chaque
/// pile ; sans pile : la liste telle quelle.
fn fuse_stacked(lights: Vec<DynLight>) -> Vec<DynLight> {
    let mut at: HashMap<[u32; 19], usize> = HashMap::with_capacity(lights.len());
    let mut out: Vec<DynLight> = Vec::with_capacity(lights.len());
    for l in lights {
        match at.entry(stack_key(&l)) {
            std::collections::hash_map::Entry::Occupied(e) => {
                let o = &mut out[*e.get()];
                let (a, b) = (o.intensity.max(0.0), l.intensity.max(0.0));
                if a + b > 0.0 {
                    for k in 0..3 {
                        o.color[k] = (o.color[k] * a + l.color[k] * b) / (a + b);
                    }
                }
                o.intensity = (a + b).min(STACK_INTENSITY_MAX);
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(out.len());
                out.push(l);
            }
        }
    }
    out
}

/// Cases de l'atlas des ombres que prend une lumière (un projecteur étroit : une ; sinon six).
fn shadow_tiles(l: &DynLight) -> usize {
    if l.kind == DynKind::Spot && l.outer_deg <= 120.0 {
        1
    } else {
        6
    }
}

/// Lumières du monde et réglages, tenus par la partie.
pub struct Lights {
    pub scene: Vec<PlacedLight>,
    pub settings: LightSettings,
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
    /// (v378) Les blocs lumineux de ces lumières (leurs boules de lumière), et ce que la
    /// recherche garde d'une fois à l'autre.
    auto_glows: Vec<Glow>,
    scanner: AutoScanner,
    /// (v378) Part des lumières du jeu allumées qui sont dans un endroit plein de lumières
    /// (0 … 1), et ce qu'il reste alors de la sphère où la lumière des blocs laisse la place
    /// (1 : toute ; 0 : rien, la lumière des blocs reste partout ; voir `torch_swap`).
    auto_crowded: f32,
    swap_scale: f32,
    auto_timer: f32,
    /// (v201) Où la dernière recherche a été faite (caméra), si elle l'a été.
    auto_center: Option<Vec3>,
    /// (v201) Réglage vidéo « torches en lumières ponctuelles » : les lumières automatiques
    /// remplacent la lumière des blocs autour de soi (voir `torch_swap`).
    pub point_torches: bool,
    /// (v443) Réglage vidéo « Rayons de lumière » : coupé, plus aucun rayon dans l'air (rayons
    /// volumétriques, traits des machines de soirée) ; la lumière sur les surfaces, les ombres
    /// et les boules de lumière restent (voir `Session::update_machines` et l'envoi des
    /// lumières au rendu). (v488) Les rayons des lasers restent aussi (`machines::Rig::no_beams`).
    pub rays_on: bool,
    /// (v224) Lumières placées chargées (indices dans `scene`, dans son ordre) : proches de
    /// la caméra, dans des chunks chargés (voir `refresh_loaded`). Elles seules sont
    /// allumées et listées dans l'éditeur.
    loaded: Vec<usize>,
    /// (v224) Changements de `scene` (voir `touch_scene`) : le relevé des lumières chargées
    /// est refait au suivant, et chaque fois que la caméra a assez bougé.
    pub scene_gen: u64,
    loaded_at: Option<(u64, Vec3)>,
    /// (v488) Secondes avant de refaire le relevé des lumières chargées même sans que rien n'ait
    /// bougé (`LOADED_EVERY`).
    loaded_in: f32,
    /// (v380) Lumières posées, chargées et allumées, une fois réunies celles d'une même pile
    /// (`fuse_stacked`) : combien, et les cases de l'atlas des ombres qu'elles prennent
    /// (refait avec `loaded`).
    placed_stacks: usize,
    placed_tiles: usize,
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
            root: root.to_path_buf(),
            dir: dir.to_path_buf(),
            next_id: 1,
            scene_dirty: false,
            settings_dirty: false,
            save_in: 0.0,
            auto: Vec::new(),
            auto_found: 0,
            auto_glows: Vec::new(),
            scanner: AutoScanner::default(),
            auto_crowded: 0.0,
            swap_scale: 1.0,
            auto_timer: 0.0,
            auto_center: None,
            point_torches: false,
            rays_on: true,
            loaded: Vec::new(),
            scene_gen: 0,
            loaded_at: None,
            loaded_in: 0.0,
            placed_stacks: 0,
            placed_tiles: 0,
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
        // (v380) Les `LOADED_MAX` endroits les plus proches, pas les `LOADED_MAX` lumières :
        // une pile de lumières au même endroit n'en compte que pour un (avant, 192 lumières
        // empilées étaient les seules chargées : toutes les autres du monde s'éteignaient).
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut spots = std::collections::HashSet::new();
        self.loaded.clear();
        for (_, i) in near {
            let key = spot_key(self.scene[i].pos());
            if spots.len() >= LOADED_MAX && !spots.contains(&key) {
                continue;
            }
            spots.insert(key);
            self.loaded.push(i);
        }
        self.loaded.sort_unstable();
        let placed = self.placed_lights();
        self.placed_stacks = placed.len();
        self.placed_tiles = placed.iter().map(shadow_tiles).sum();
    }

    /// (v380) Les lumières posées à dessiner : chargées et allumées, celles d'une même pile
    /// réunies (`fuse_stacked`).
    fn placed_lights(&self) -> Vec<DynLight> {
        fuse_stacked(
            self.loaded()
                .map(|i| &self.scene[i])
                .filter(|l| l.on)
                .map(|l| l.to_dyn())
                .collect(),
        )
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

    /// (v309) Les lumières de la scène à leur place absolue (celle du fichier).
    fn scene_abs(&self) -> Vec<PlacedLight> {
        self.scene
            .iter()
            .map(|l| {
                let mut l = l.clone();
                l.position = self.abs_of(l.position);
                l
            })
            .collect()
    }

    /// (v488) Les lumières du monde telles qu'elles sont maintenant, écrites dans un autre
    /// dossier `dir` : la copie d'une carte (« Télécharger la carte ») les emporte.
    pub fn save_copy(&self, dir: &Path) -> std::io::Result<()> {
        save_scene(dir, &self.scene_abs())
    }

    /// Enregistre tout de suite ce qui a changé.
    pub fn save_now(&mut self) {
        if self.scene_dirty {
            self.scene_dirty = false;
            // (v309) À leur place absolue.
            let abs = self.scene_abs();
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
        // (v488) Au moins deux fois par seconde : les chunks arrivés depuis (`LOADED_EVERY`).
        self.loaded_in -= dt;
        let due = self.loaded_in <= 0.0;
        if due {
            self.loaded_in = LOADED_EVERY;
        }
        self.refresh_loaded(world, cam, due);
        if self.auto_on() && active {
            self.auto_timer -= dt;
            if self.auto_timer <= 0.0 {
                self.auto_timer = 0.25;
                let scan = self.scanner.scan(
                    world,
                    cam,
                    self.settings.auto_radius as f32,
                    self.settings.auto_culling,
                );
                self.auto = scan.lights;
                self.auto_glows = scan.glows;
                self.auto_found = scan.found;
                self.auto_center = Some(cam);
                let on = self.auto_active();
                self.auto_crowded = if on == 0 {
                    0.0
                } else {
                    scan.crowded.iter().take(on).filter(|c| **c).count() as f32 / on as f32
                };
                // (v375) Dans le journal : les blocs lumineux trouvés autour de soi, les
                // lumières qu'ils donnent (un amas : une seule) et celles qui ont leur lumière
                // ponctuelle (la place manque pour les autres : voir `point_cap`). (v378) Et
                // ce qu'il y en avait avant de réunir celles des endroits qui en sont pleins.
                minelib_render::perf::gauge("blocs lumineux trouvés", scan.found as f32);
                minelib_render::perf::gauge("lumières du jeu avant de les réunir", scan.single as f32);
                minelib_render::perf::gauge("lumières du jeu", self.auto.len() as f32);
                minelib_render::perf::gauge("lumières du jeu allumées", self.auto_active() as f32);
                minelib_render::perf::gauge(
                    "lumières du jeu : rayon où la lumière des blocs laisse la place",
                    self.torch_swap().map_or(0.0, |s| s.1),
                );
            }
            // (v378) Dans un endroit plein de lumières, la lumière des blocs reste : la sphère
            // où elle laisse la place se referme (en deux secondes, pas d'un coup).
            let want = swap_scale_for(self.auto_crowded);
            let step = (dt * 0.5).max(0.0);
            self.swap_scale += (want - self.swap_scale).clamp(-step, step);
        } else if self.auto_center.is_some() || !self.auto.is_empty() {
            self.auto.clear();
            self.auto_glows.clear();
            self.auto_crowded = 0.0;
            self.swap_scale = 1.0;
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
        // (v378) Avec les cases que l'atlas a quand il en faut beaucoup (`shadow_layout`) :
        // 1024 à toutes les qualités, 169 lumières.
        let (atlas, tile) = minelib_render::shadow_layout(self.settings.render.shadow_quality, true);
        let per = (atlas / tile.max(1)) as usize;
        // (v380) Une pile de lumières posées au même endroit : la place d'une seule.
        (per * per).saturating_sub(self.placed_tiles + 6) / 6
    }

    /// (v201) Torches en lumières ponctuelles : centre et rayon de la sphère où chaque bloc
    /// lumineux a sa lumière (la lumière des blocs y laisse la place) : celle de la
    /// recherche, ou jusqu'à la dernière lumière gardée quand il y en a plus que de place.
    ///
    /// (v378) Dans un endroit plein de lumières (une carte éclairée partout, comme Nuke), la
    /// lumière des blocs reste : c'est elle qui éclaire les plafonds et tout ce que les
    /// lumières ne voient pas en face ; sans elle, la pièce est plus sombre qu'avant (plafond
    /// d'un couloir de Nuke : 106 sur 255 avec elle, 32 sans). Jusqu'à la v377 elle y restait
    /// déjà, faute de place : seules les 41 lumières les plus proches avaient la leur, à 10
    /// blocs, et la sphère s'arrêtait là. La sphère se referme donc selon la part des lumières
    /// allumées qui sont dans un tel endroit (`swap_scale_for`) ; ailleurs (quelques torches),
    /// rien ne change.
    pub fn torch_swap(&self) -> Option<(Vec3, f32)> {
        let center = self.auto_center.filter(|_| self.point_torches)?;
        let n = self.auto_active();
        let radius = if n < self.auto.len() {
            n.checked_sub(1)
                .map_or(0.0, |last| self.auto[last].pos.distance(center))
        } else {
            self.settings.auto_radius as f32
        };
        // (Jamais tout à fait fermée : les lumières du jeu sont là, la torche tenue aussi.)
        (radius > 0.0).then_some((center, (radius * self.swap_scale).max(0.01)))
    }

    /// Nombre de lumières automatiques actives.
    pub fn auto_active(&self) -> usize {
        let n = self
            .auto
            .len()
            .min(self.settings.auto_max as usize)
            .min(minelib_render::MAX_DYN_LIGHTS.saturating_sub(self.placed_stacks + 1));
        if self.point_torches {
            n.min(self.point_cap())
        } else {
            n
        }
    }

    /// (v251) Boules de lumière des lumières chargées et allumées qui en ont une (`ball`).
    /// (v365) Des projecteurs aussi (avant : des lumières ponctuelles seulement).
    pub fn balls(&self) -> Vec<Ball> {
        let auto = if self.auto_on() && self.settings.auto_ball > 0.0 {
            self.auto_active()
        } else {
            0
        };
        // (v380) Les boules d'une pile de lumières posées au même endroit (même rayon, mêmes
        // bords) : une seule, de la somme de leurs forces (`STACK_BALL_MAX` au plus). Avant,
        // 500 boules dessinées l'une sur l'autre.
        let mut placed: Vec<Ball> = Vec::new();
        let mut at: HashMap<([i32; 3], u32, u32), usize> = HashMap::new();
        for l in self.loaded().map(|i| &self.scene[i]).filter(|l| l.on) {
            let Some(b) = l.ball() else {
                continue;
            };
            match at.entry((spot_key(l.pos()), l.ball.to_bits(), l.ball_edge.to_bits())) {
                std::collections::hash_map::Entry::Occupied(e) => {
                    let o = &mut placed[*e.get()];
                    let sum = o.force + b.force;
                    if sum > 0.0 {
                        for k in 0..3 {
                            o.color[k] = (o.color[k] * o.force + b.color[k] * b.force) / sum;
                        }
                    }
                    o.force = sum.min(STACK_BALL_MAX);
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(placed.len());
                    placed.push(b);
                }
            }
        }
        placed
            .into_iter()
            // (v365) Celles des lumières du jeu (torches, blocs lumineux) : la même boule pour
            // toutes (onglet Auto), de la couleur de chacune.
            // (v378) Une par bloc lumineux, aussi quand une lumière en réunit plusieurs.
            .chain(
                self.auto_glows
                    .iter()
                    .filter(|g| g.light < auto)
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
        // (v380) Celles d'une même pile : une seule.
        let mut out = self.placed_lights();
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
                    // (v378) Avec les torches ponctuelles (les murs arrêtent leur lumière) :
                    // allumée avec sa carte d'ombre, pas avant.
                    wait_for_map: self.point_torches,
                    ..l.to_dyn()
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
        let d = l.to_dyn();
        assert_eq!(d.kind, DynKind::Spot);
        assert_eq!(
            d.range, 20.0,
            "un projecteur porte à sa portée, pas à son rayon"
        );
        assert_eq!((d.outer_deg, d.inner_deg), (40.0, 25.0));
        assert_eq!(d.beam, 0.0, "rayons coupés");
        // (v367) Plus de gobo, même nommé dans le fichier.
        assert_eq!(d.gobo, None);
        assert!((d.color[1] - 0.5f32.powf(2.2)).abs() < 1e-6);
        // Bord plus doux que l'angle : l'intérieur garde 1°.
        l.edge = 60.0;
        assert_eq!(l.inner_angle(), 1.0);
        // Ponctuelle : son rayon.
        l.kind = Kind::Point;
        let p = l.to_dyn();
        assert_eq!((p.range, p.gobo), (3.0, None));
    }

    /// (v380) « Analyse quand Haumax a mis 500 projecteurs au même endroit, et fais ce qu'on
    /// devrait faire pour ça » : des lumières posées au même endroit avec les mêmes réglages
    /// sont dessinées comme une seule (la somme de leurs intensités, plafonnée ; leurs boules
    /// de même) ; la pile ne prend qu'une place parmi les lumières chargées, les autres
    /// lumières du monde restent allumées ; sans pile, rien ne change.
    #[test]
    fn lights_stacked_at_one_place_are_drawn_as_one() {
        use minelib_world::ChunkPos;
        let root = std::env::temp_dir().join(format!("minelib-pile-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut w = World::new(0);
        for cx in -2..=2 {
            for cz in -2..=2 {
                w.ensure_chunk(ChunkPos { x: cx, z: cz });
            }
        }
        let cam = Vec3::new(0.5, 120.5, 0.5);
        let spot = |x: f64, color: [f32; 3]| PlacedLight {
            kind: Kind::Spot,
            position: [x, 121.0, 3.0],
            angle: 40.0,
            range: 20.0,
            intensity: 2.0,
            color,
            ball: 0.5,
            ..Default::default()
        };
        let mut l = Lights::load(&root, &root);
        // Sans pile : chaque lumière la sienne, telle quelle.
        for k in 0..5 {
            l.scene.push(spot(k as f64 * 3.0, [1.0, 0.5, 0.25]));
        }
        l.touch_scene();
        l.update(0.1, &w, cam, true);
        let plain: Vec<DynLight> = l.scene.iter().map(|p| p.to_dyn()).collect();
        assert_eq!(l.frame_lights(), plain);
        assert_eq!((l.balls().len(), l.placed_stacks, l.placed_tiles), (5, 5, 5));
        // 300 projecteurs rouges et 100 bleus au même endroit, deux fois plus forts ; un autre
        // au même endroit mais plus large ; et les cinq d'avant.
        for k in 0..400 {
            let mut s = spot(-6.0, if k < 300 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] });
            s.intensity = if k < 300 { 0.1 } else { 0.2 };
            l.scene.push(s);
        }
        let mut wide = spot(-6.0, [0.0, 1.0, 0.0]);
        wide.angle = 90.0;
        l.scene.push(wide);
        l.touch_scene();
        l.update(0.1, &w, cam, true);
        assert_eq!(l.loaded().count(), 406, "toutes chargées : six endroits");
        let drawn = l.frame_lights();
        assert_eq!(drawn.len(), 7, "la pile : une lumière ; le projecteur large : la sienne");
        assert_eq!((l.placed_stacks, l.placed_tiles), (7, 7));
        let pile = drawn
            .iter()
            .find(|d| d.pos[0] == -6.0 && d.outer_deg == 40.0)
            .expect("la pile");
        // 300 × 0,1 de rouge et 100 × 0,2 de bleu : 50 d'intensité, trois cinquièmes de rouge.
        assert!((pile.intensity - 50.0).abs() < 1e-2, "{}", pile.intensity);
        assert!((pile.color[0] - 0.6).abs() < 1e-3 && (pile.color[2] - 0.4).abs() < 1e-3, "{:?}", pile.color);
        assert_eq!(pile.id, l.scene[5].id, "la carte d'ombre de la première");
        // Leurs boules (celle du projecteur large avec : même place, même rayon) : une seule,
        // plafonnée.
        let balls = l.balls();
        assert_eq!(balls.len(), 6);
        assert!(balls.iter().any(|b| b.at[0] == -6.0 && b.force == STACK_BALL_MAX));
        // Plus fort que le plafond : coupé.
        for s in &mut l.scene[5..405] {
            s.intensity = 20.0;
        }
        l.touch_scene();
        l.update(0.1, &w, cam, true);
        let top = l.frame_lights().iter().map(|d| d.intensity).fold(0.0, f32::max);
        assert_eq!(top, STACK_INTENSITY_MAX);
        // Une pile de plus de lumières qu'on n'en charge : les autres endroits restent là.
        let mut l = Lights::load(&root, &root);
        for _ in 0..(LOADED_MAX + 50) {
            l.scene.push(spot(-6.0, [1.0; 3]));
        }
        l.scene.push(spot(9.0, [1.0; 3]));
        l.touch_scene();
        l.update(0.1, &w, cam, true);
        assert_eq!(l.frame_lights().len(), 2);
        assert!(l.is_loaded(l.scene.len() - 1), "la lumière seule est chargée");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (v488) Une lumière dont le chunk arrive après le premier relevé s'allume sans que la
    /// caméra ait à bouger : le relevé des lumières chargées est refait deux fois par seconde
    /// (`LOADED_EVERY`). Avant, il n'était refait qu'après 4 blocs de déplacement : un
    /// projecteur posé dans un chunk encore absent à l'arrivée restait éteint tant qu'on ne
    /// bougeait pas.
    #[test]
    fn a_light_whose_chunk_arrives_later_turns_on_without_moving() {
        use minelib_world::ChunkPos;
        let root = std::env::temp_dir().join(format!("minelib-releve-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut w = World::new(0);
        w.ensure_chunk(ChunkPos { x: 0, z: 0 });
        let cam = Vec3::new(0.5, 120.5, 0.5);
        let mut l = Lights::load(&root, &root);
        l.scene.push(PlacedLight {
            kind: Kind::Spot,
            position: [40.5, 121.0, 3.0],
            range: 20.0,
            ..Default::default()
        });
        l.touch_scene();
        l.update(0.1, &w, cam, true);
        assert_eq!(l.loaded().count(), 0, "son chunk n'est pas là");
        // Son chunk arrive ; la caméra ne bouge pas.
        w.ensure_chunk(ChunkPos { x: 2, z: 0 });
        l.update(0.1, &w, cam, true);
        assert_eq!(l.loaded().count(), 0, "pas encore l'heure du relevé");
        for _ in 0..5 {
            l.update(0.1, &w, cam, true);
        }
        assert_eq!(l.loaded().count(), 1, "relevé refait en une demi-seconde");
        assert_eq!(l.frame_lights().len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (v488) « Quand je télécharge une carte par Échap, les lumières (touche L) aussi doivent
    /// être importées » : `save_copy` écrit les lumières de la partie dans le dossier de la
    /// copie, à leur place absolue (la partie compte depuis son origine), sans toucher à
    /// celles du monde ; relues de la copie, ce sont les mêmes. `Session::download_copy`
    /// l'appelle, et recopie les écrans vidéo.
    #[test]
    fn the_copy_of_a_map_takes_its_lights() {
        let root = std::env::temp_dir().join(format!("minelib-copie-lum-{}", std::process::id()));
        let (here, copy) = (root.join("monde"), root.join("copie"));
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&copy).unwrap();
        let mut l = Lights::load(&root, &here);
        l.set_origin([1024, 0, -2048]);
        let p = PlacedLight {
            kind: Kind::Spot,
            name: "Projecteur 4".into(),
            position: [-173.8, 213.3, -78.7],
            range: 39.5,
            angle: 115.0,
            ..Default::default()
        };
        l.scene.push(p.clone());
        l.scene.push(PlacedLight {
            name: "Lumière 1".into(),
            on: false,
            ..Default::default()
        });
        l.save_copy(&copy).unwrap();
        assert!(
            !here.join(SCENE_FILE).exists(),
            "le monde lui-même n'est pas touché"
        );
        let back = load_scene(&copy);
        assert_eq!(back.len(), 2);
        assert_eq!(
            (back[0].name.as_str(), back[0].range, back[0].angle),
            ("Projecteur 4", 39.5, 115.0)
        );
        // À sa place absolue : celle de la partie, plus son origine.
        assert_eq!(back[0].position, [-173.8 + 1024.0, 213.3, -78.7 - 2048.0]);
        assert!(!back[1].on, "éteinte, mais là");
        // Sans lumière : pas de fichier.
        let empty = root.join("vide");
        std::fs::create_dir_all(&empty).unwrap();
        Lights::load(&root, &here).save_copy(&empty).unwrap();
        assert!(!empty.join(SCENE_FILE).exists());
        let session = include_str!("session.rs");
        let body = &session[session.find("pub fn download_copy(").unwrap()..];
        let body = &body[..body.find("\n    }\n").unwrap()];
        assert!(body.contains("self.lights.save_copy(&dir)?"));
        assert!(
            body.contains("crate::screen::save(&dir, &self.screens, self.world.origin_blocks())")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (v365) « Que l'un puisse se transformer en l'autre » : une lumière change de sorte en
    /// gardant sa portée et tout le reste ; l'angle du faisceau va de 1 à 360°, 360 : une
    /// lumière ponctuelle ; la boule de lumière vaut pour les deux. Le texte du fichier ne change pas pour les lumières d'avant.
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
        assert_eq!((l.beam_angle(), l.reach()), (64.0, 23.0));
        // Projecteur → ponctuelle : la même portée, tout autour.
        let was = l.clone();
        l.set_kind(Kind::Point);
        assert_eq!((l.kind, l.beam_angle(), l.reach()), (Kind::Point, ANGLE_ALL, 23.0));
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
        let d = l.to_dyn();
        assert_eq!((d.kind, d.outer_deg, d.inner_deg, d.range), (DynKind::Spot, 200.0, 188.0, 40.0));
        // (v367) Le nom de son ancien gobo reste dans le fichier, sans effet.
        assert!(d.gobo.is_none() && l.gobo == "x" && l.to_text().contains("\"gobo\":\"x\""));
        // Les bornes : un faisceau de 1 à 359°, la même portée au plus pour les deux sortes.
        l.angle = 500.0;
        l.radius = 500.0;
        l.range = 500.0;
        l.sanitize();
        assert_eq!((l.angle, l.radius, l.range), (ANGLE_MAX, REACH_MAX, REACH_MAX));
        // Ses rayons : la loi de sa sorte tant qu'on n'y touche pas, puis celle qu'on règle,
        // gardée d'une sorte à l'autre, bornée.
        assert_eq!((l.beam_fade_shown(), l.to_dyn().beam_fade), (0.0, None));
        l.set_kind(Kind::Point);
        assert_eq!(l.beam_fade_shown(), 1.0);
        l.beam_fade = Some(7.0);
        l.sanitize();
        l.set_kind(Kind::Spot);
        assert_eq!((l.beam_fade_shown(), l.to_dyn().beam_fade), (1.0, Some(1.0)));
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
        // Un amas de 8 blocs dans un même cube de 4 : une seule lumière. (v378) Dans celui de
        // ses blocs qui est le plus près de son milieu (le premier, à égalité) : à leur milieu
        // (5, y + 1, 5), elle était dans un de ses blocs, qui l'arrêtait tout entière.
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
        assert!(m[0].pos.distance(Vec3::new(4.5, y as f32 + 0.5, 4.5)) < 1e-4);
        assert!(m[0].radius > 12.0 && m[0].inside);
        assert_eq!(w2.get(4, y, 4), glow, "dans un de ses blocs");
    }

    /// Un monde vide autour de l'origine, pour les essais des lumières réunies.
    fn crowd_world() -> World {
        use minelib_world::ChunkPos;
        let mut w = World::new(0);
        for cz in -1..=2 {
            for cx in -1..=2 {
                w.ensure_chunk(ChunkPos { x: cx, z: cz });
            }
        }
        // (De l'air partout où l'essai pose ses blocs.)
        for x in -8..40 {
            for z in -8..40 {
                for y in 196..216 {
                    w.set(x, y, z, minelib_world::BlockId::AIR);
                }
            }
        }
        w
    }

    /// (v378) « Les lumières ponctuelles, je veux qu'elles chargent de plus loin : je rentre
    /// dans une pièce, elle n'est pas totalement éclairée » ; « 200 FPS avec les lumières
    /// ponctuelles ». Dans un endroit plein de lumières (Nuke : 60 à moins de 12 blocs), celles
    /// d'un même cube de 8 blocs qui éclairent le même endroit sont réunies en une seule, de la
    /// somme de leurs forces ; un mur entre elles les sépare ; les cubes sont ceux du monde, pas
    /// ceux de la caméra ; chaque bloc lumineux garde sa boule de lumière.
    #[test]
    fn a_place_full_of_lights_gets_one_light_for_several() {
        let mut w = crowd_world();
        let lamp = minelib_world::registry::registry().by_key("light:15").unwrap();
        assert!(!lamp.def().full && lamp.def().light.is_some());
        let y = 204;
        // 144 lampes, une tous les 2 blocs, sur 24 blocs de côté : 16 par cube de 8.
        for x in (0..24).step_by(2) {
            for z in (0..24).step_by(2) {
                w.set(x, y, z, lamp);
            }
        }
        let cam = Vec3::new(12.0, y as f32, 12.0);
        let mut scanner = AutoScanner::default();
        let s = scanner.scan(&w, cam, 60.0, true);
        assert_eq!((s.found, s.single), (144, 144));
        assert_eq!(s.lights.len(), 9, "une par cube de 8 blocs");
        assert_eq!(s.glows.len(), 144, "chaque lampe garde sa boule de lumière");
        let one = (lamp.def().light.unwrap().iter().copied().max().unwrap() as f32) / 255.0;
        for (k, l) in s.lights.iter().enumerate() {
            // À la place d'une des lampes (dans sa case), de la force des 16.
            let c = l.pos.floor().as_ivec3();
            assert_eq!(w.get(c.x, c.y, c.z), lamp);
            assert!(l.inside);
            assert!((l.strength - (16.0 * one).min(MERGE_STRENGTH_MAX)).abs() < 1e-3, "{}", l.strength);
            // Un peu plus large qu'une seule, pas beaucoup (elle est près de leur milieu).
            assert!(l.radius > 10.0 && l.radius < 12.0, "{}", l.radius);
            assert_eq!(s.glows.iter().filter(|g| g.light == k).count(), 16);
            for g in s.glows.iter().filter(|g| g.light == k) {
                assert_eq!(merge_cell_of(g.pos), merge_cell_of(l.pos));
            }
        }
        // Triées de la plus proche à la plus lointaine.
        assert!(s
            .lights
            .windows(2)
            .all(|p| p[0].pos.distance(cam) <= p[1].pos.distance(cam)));
        // Vues d'ailleurs : les mêmes lumières (rien ne change quand on se déplace).
        let other = AutoScanner::default().scan(&w, Vec3::new(3.0, y as f32 + 4.0, 20.0), 60.0, true);
        let key = |l: &AutoLight| (l.pos.to_array().map(f32::to_bits), l.strength.to_bits());
        let mut a: Vec<_> = s.lights.iter().map(key).collect();
        let mut b: Vec<_> = other.lights.iter().map(key).collect();
        a.sort();
        b.sort();
        assert_eq!(a, b);
        // Un mur plein à travers les cubes du bord (x = 3) : de chaque côté, sa lumière.
        for z in -8..32 {
            for yy in y - 8..y + 8 {
                w.set(3, yy, z, minelib_world::BlockId::STONE);
            }
        }
        // (v380) Les chunks du mur ont changé : leurs cubes sont réunis de nouveau dès la
        // recherche suivante (le temps de calcul ne manque pas ici).
        let unbounded = std::time::Duration::from_secs(60);
        let last = scanner.scan_within(&w, cam, 60.0, true, unbounded);
        assert_eq!(last, AutoScanner::default().scan_within(&w, cam, 60.0, true, unbounded));
        assert_eq!(last.lights.len(), 12, "trois cubes coupés en deux par le mur");
        for (k, l) in last.lights.iter().enumerate() {
            for g in last.glows.iter().filter(|g| g.light == k) {
                assert_eq!(g.pos.x < 3.0, l.pos.x < 3.0, "pas à travers le mur");
            }
        }
        assert!(s.crowded.iter().all(|c| *c) && s.crowded.len() == 9);
        // Peu de lumières (une pièce et ses quelques torches) : chacune la sienne, comme avant.
        let mut few = crowd_world();
        for (x, z) in [(1, 1), (3, 1), (1, 5), (6, 6), (2, 3)] {
            few.set(x, y, z, lamp);
        }
        let s = AutoScanner::default().scan(&few, cam, 60.0, true);
        assert_eq!((s.lights.len(), s.single, s.glows.len()), (5, 5, 5));
        assert!(s.lights.iter().all(|l| l.radius == 10.0 && (l.strength - one).abs() < 1e-6));
        assert!(s.crowded.iter().all(|c| !*c));
        // Dans l'endroit plein de lumières, la lumière des blocs reste (c'est elle qui éclaire
        // les plafonds) : la sphère où elle laisse la place se referme, en deux secondes ; avec
        // quelques torches, elle garde toute sa taille.
        assert_eq!((swap_scale_for(0.0), swap_scale_for(0.2), swap_scale_for(0.6), swap_scale_for(1.0)), (1.0, 1.0, 0.0, 0.0));
        assert!((swap_scale_for(0.4) - 0.5).abs() < 1e-6);
        let root = std::env::temp_dir().join(format!("minelib-pleines-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut l = Lights::load(&root, &root);
        l.point_torches = true;
        l.update(0.1, &w, cam, true);
        assert_eq!(l.auto_crowded, 1.0);
        let (_, r0) = l.torch_swap().unwrap();
        assert!(r0 > 40.0, "pas d'un coup : {r0}");
        for _ in 0..25 {
            l.update(0.1, &w, cam, true);
        }
        let (_, r) = l.torch_swap().unwrap();
        assert!(r <= 0.011 && r > 0.0, "{r}");
        assert_eq!(l.frame_lights().len(), 12, "les lumières, elles, sont toutes là");
        let mut l = Lights::load(&root, &root);
        l.point_torches = true;
        for _ in 0..25 {
            l.update(0.1, &few, cam, true);
        }
        assert_eq!(l.torch_swap().unwrap().1, l.settings.auto_radius as f32);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// (v378) Des blocs lumineux qui se touchent (deux bougies sur des blocs voisins, une
    /// rangée de lampes collées) : une seule lumière, de la somme de leurs forces ; chacun
    /// garde sa boule de lumière. Avant : autant de lumières au même endroit, toutes calculées
    /// à chaque pixel qu'elles éclairent (Nuke : 234 des 648 lumières du site A en avaient une
    /// autre à moins d'un bloc et demi).
    #[test]
    fn luminous_blocks_that_touch_make_one_light() {
        let mut w = crowd_world();
        let lamp = minelib_world::registry::registry().by_key("light:15").unwrap();
        let one = (lamp.def().light.unwrap().iter().copied().max().unwrap() as f32) / 255.0;
        let y = 204;
        // Voisines par une face ; par une arête ; à deux blocs (elles ne se touchent pas) ;
        // par une arête, un bloc plein de chaque côté (rien ne passe de l'une à l'autre).
        for (x, z) in [(2, 2), (3, 2), (10, 10), (11, 11), (20, 2), (22, 2), (30, 30), (31, 31)] {
            w.set(x, y, z, lamp);
        }
        w.set(31, y, 30, minelib_world::BlockId::STONE);
        w.set(30, y, 31, minelib_world::BlockId::STONE);
        // Une rangée de six lampes collées : une lumière pour trois.
        for x in 0..6 {
            w.set(x, y, 20, lamp);
        }
        let cam = Vec3::new(12.0, y as f32, 12.0);
        let s = AutoScanner::default().scan(&w, cam, 60.0, true);
        assert_eq!((s.found, s.single, s.glows.len()), (14, 14, 14));
        assert_eq!(s.lights.len(), 8, "{:?}", s.lights);
        assert!(s.crowded.iter().all(|c| !*c));
        let at = |x: f32, z: f32| {
            let p = Vec3::new(x, y as f32 + 0.5, z);
            let k = s.lights.iter().position(|l| l.pos.distance(p) < 1e-4);
            k.map(|k| (s.lights[k], s.glows.iter().filter(|g| g.light == k).count()))
        };
        let (pair, n) = at(2.5, 2.5).expect("à la place d'une des deux");
        assert_eq!(n, 2);
        assert!((pair.strength - 2.0 * one).abs() < 1e-6 && (pair.radius - 10.25).abs() < 1e-4);
        assert!(at(3.5, 2.5).is_none());
        assert_eq!(at(10.5, 10.5).map(|v| v.1), Some(2));
        assert!(at(11.5, 11.5).is_none());
        for (x, z) in [(20.5, 2.5), (22.5, 2.5), (30.5, 30.5), (31.5, 31.5)] {
            let (l, n) = at(x, z).expect("chacune la sienne");
            assert_eq!((n, l.radius), (1, 10.0));
            assert!((l.strength - one).abs() < 1e-6);
        }
        // La rangée : deux lumières, au milieu de chaque moitié.
        for x in [1.5, 4.5] {
            let (l, n) = at(x, 20.5).expect("au milieu de ses trois lampes");
            assert_eq!(n, 3);
            assert!((l.strength - 3.0 * one).abs() < 1e-6 && l.inside);
        }
        assert!(TOUCH < 2.0 && TOUCH_SPAN >= 2.0);
    }

    /// (v380) « Je ne suis pas encore à 150 au minimum » : la recherche des lumières du jeu ne
    /// refait pas, quand la caméra bouge, ce qui ne dépend pas d'elle (les cubes réunis sont
    /// gardés tant que leurs blocs ne changent pas) ; ce qui est à refaire l'est dans la limite
    /// d'un temps de calcul, le reste à la recherche suivante (en attendant, chacun sa lumière) ;
    /// et le résultat est le même que tout refaire d'un coup.
    #[test]
    fn the_search_keeps_what_does_not_depend_on_the_camera() {
        let mut w = crowd_world();
        let lamp = minelib_world::registry::registry().by_key("light:15").unwrap();
        let y = 204;
        for x in (0..24).step_by(2) {
            for z in (0..24).step_by(2) {
                w.set(x, y, z, lamp);
            }
        }
        let unbounded = std::time::Duration::from_secs(60);
        let mut scanner = AutoScanner::default();
        let a = scanner.scan_within(&w, Vec3::new(12.0, y as f32, 12.0), 60.0, true, unbounded);
        assert_eq!(a.lights.len(), 9);
        // La caméra bouge : rien à refaire (pas de temps de calcul : le même résultat, pris
        // tel quel), et le même que tout refaire depuis cette place.
        for k in 0..12 {
            let cam = Vec3::new(4.0 + k as f32 * 1.7, y as f32 + 2.0, 10.0 - k as f32);
            let kept = scanner.scan_within(&w, cam, 60.0, true, std::time::Duration::ZERO);
            assert_eq!(kept, AutoScanner::default().scan_within(&w, cam, 60.0, true, unbounded), "{cam}");
        }
        // Sans temps de calcul du tout, une première recherche : chacun sa lumière ; les
        // suivantes réunissent ce que le temps permet (ici, tout).
        let mut slow = AutoScanner::default();
        let cam = Vec3::new(12.0, y as f32, 12.0);
        let first = slow.scan_within(&w, cam, 60.0, true, std::time::Duration::ZERO);
        assert_eq!((first.lights.len(), first.glows.len()), (144, 144));
        assert_eq!(slow.scan_within(&w, cam, 60.0, true, unbounded), a);
        // Un bloc changé dans un chunk : ses cubes seulement sont à refaire ; sans temps de
        // calcul, ceux dont les blocs lumineux n'ont pas changé gardent leur réunion d'avant.
        w.set(30, y + 3, 30, minelib_world::BlockId::STONE);
        let stale = slow.scan_within(&w, cam, 60.0, true, std::time::Duration::ZERO);
        assert_eq!(stale.lights.len(), 9);
        // Une lampe de plus dans un cube : celui-là, chacun sa lumière en attendant.
        w.set(1, y, 1, lamp);
        let waiting = slow.scan_within(&w, cam, 60.0, true, std::time::Duration::ZERO);
        assert_eq!(waiting.lights.len(), 8 + 17, "{}", waiting.lights.len());
        assert_eq!(slow.scan_within(&w, cam, 60.0, true, unbounded).lights.len(), 9);
    }

    /// (v378) Deux lumières ne sont réunies que si elles éclairent le même endroit : celle de
    /// la pièce d'à côté, vue par une porte d'un bloc, garde la sienne.
    #[test]
    fn a_light_seen_through_a_door_keeps_its_own() {
        let mut w = crowd_world();
        let y = 204;
        let at = |x: f32| AutoLight {
            pos: Vec3::new(x, y as f32 + 0.5, 4.5),
            rgb: [255; 3],
            strength: 1.0,
            radius: 10.0,
            inside: false,
        };
        let (a, b) = (at(1.5), at(6.5));
        assert!(clear_path(&w, a.pos, b.pos) && same_space(&w, &a, &b), "rien entre elles");
        // Un mur entre elles, percé d'une porte d'un bloc sur leur ligne.
        for z in -4..12 {
            for yy in y - 4..y + 5 {
                w.set(4, yy, z, minelib_world::BlockId::STONE);
            }
        }
        assert!(!clear_path(&w, a.pos, b.pos) && !same_space(&w, &a, &b), "le mur");
        w.set(4, y, 4, minelib_world::BlockId::AIR);
        assert!(clear_path(&w, a.pos, b.pos), "par la porte");
        assert!(!same_space(&w, &a, &b), "mais pas la pièce autour");
        // Un plafond de dalles ou de trappes sépare deux étages (Nuke : une lumière de l'étage
        // du dessus prenait celles de la pièce du dessous, qui restait dans le noir) ; une
        // clôture ou une lanterne, non.
        let reg = minelib_world::registry::registry();
        let stops = |key: &str| stops_light(reg.by_key(key).unwrap_or_else(|| panic!("{key}")).def());
        for key in ["stone", "slab:planks_oak:top", "slab:planks_oak:bottom", "leaves_oak"] {
            assert!(stops(key), "{key}");
        }
        for key in ["air", "glass", "light:15", "soul_lantern:hanging", "torch", "glow_lichen:0"] {
            assert!(!stops(key), "{key}");
        }
        use minelib_world::registry::Shape;
        for d in &reg.defs {
            match d.shape {
                Shape::Stairs { .. } | Shape::Panel { .. } if !d.translucent && d.solid => {
                    assert!(stops_light(d), "{}", d.key)
                }
                Shape::Post(_) | Shape::Cross | Shape::Torch | Shape::Invisible | Shape::Air => {
                    assert!(!stops_light(d), "{}", d.key)
                }
                _ => {}
            }
        }
        let (low, high) = (at(1.5), AutoLight { pos: Vec3::new(1.5, y as f32 + 2.5, 4.5), ..at(1.5) });
        let mut floors = crowd_world();
        assert!(same_space(&floors, &low, &high));
        let slab = reg.by_key("slab:planks_oak:top").unwrap();
        for x in -4..8 {
            for z in -4..12 {
                floors.set(x, y + 1, z, slab);
            }
        }
        assert!(!clear_path(&floors, low.pos, high.pos) && !same_space(&floors, &low, &high));
        // Le verre n'arrête pas la lumière.
        let glass = minelib_world::registry::registry().by_key("glass").unwrap();
        assert!(!glass.def().full);
        for z in -4..12 {
            for yy in y - 4..y + 5 {
                w.set(4, yy, z, glass);
            }
        }
        assert!(same_space(&w, &a, &b), "une vitre");
        // Plusieurs lumières en une : leurs couleurs mêlées selon leur force.
        let red = AutoLight { rgb: [255, 0, 0], ..a };
        let blue = AutoLight { rgb: [0, 0, 255], strength: 0.5, ..b };
        let f = fuse(&[red, blue]);
        assert_eq!((f.pos, f.inside), (red.pos, red.inside));
        assert_eq!((f.rgb[0], f.rgb[1]), (255, 0));
        assert!(f.rgb[2] > 150 && f.rgb[2] < 220, "{:?}", f.rgb);
        assert!((f.strength - 1.5).abs() < 1e-6 && (f.radius - 11.25).abs() < 1e-4);
        assert_eq!(fuse(&[red]), red);
        let many = vec![a; 40];
        assert_eq!(fuse(&many).strength, MERGE_STRENGTH_MAX);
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
        // Qualité Ultra : 64 cases seulement. (v378) L'atlas en a 1024 quand il en faut plus
        // (`shadow_layout`) : les 23 encore, toutes allumées avec leur carte d'ombre
        // seulement.
        l.settings.render.shadow_quality = 3;
        assert_eq!(l.frame_lights().len(), 23);
        assert!(l.frame_lights().iter().all(|d| d.wait_for_map));
        assert_eq!(l.point_cap(), (32 * 32 - 6) / 6);
        // Pas plus que le réglage : 9 lumières ; la lumière des blocs revient après la
        // dernière (à 16 blocs).
        l.settings.auto_max = 9;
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
