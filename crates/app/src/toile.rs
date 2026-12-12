//! (v510) Les menus sur téléphone : « l'interface trop petite sur téléphone. Un bouton de menu
//! y fait environ 3 mm, et le téléphone est déjà à la taille la plus petite que les menus
//! acceptent. Il faut des menus faits pour le téléphone (moins de choses par écran, des listes
//! qui défilent), pas seulement un agrandissement » ; « tu fais » (Viendax, 12 décembre, 21 h).
//!
//! Les menus du jeu sont dessinés à une échelle entière (`menu::Ctx::s`, un point de menu = `s`
//! pixels), la plus grande qui leur laisse au moins 300 points de haut : sur un téléphone en
//! paysage, 3 (un bouton de 20 points fait 60 pixels, environ 3,5 mm). Ici, sur téléphone,
//! l'échelle vient de la taille réelle de l'écran : un bouton d'environ 7 mm sous le doigt
//! (`echelle`). Le menu garde ses 300 points de haut, sur une **toile** plus haute que l'écran ;
//! l'écran en montre une partie, et **défile d'un doigt** (`Defilement`) : un glissé vers le haut
//! ou le bas fait défiler, une tape clique, comme avant. Une barre fine, à droite, dit où l'on est
//! dans la toile.
//!
//! Un menu trop large pour ses points (deux colonnes, une liste à colonnes) dit sa largeur
//! minimale (`largeur_min` dans `main.rs`) : l'échelle descend juste assez pour qu'il tienne en
//! largeur. Moins de choses par écran : chaque écran est rangé pour le téléphone l'un après
//! l'autre (le titre, la pause, les paramètres d'abord).

use minelib_platform::{Finger, FingerPhase};

/// Le bouton d'un menu fait 20 points de haut : à cette échelle (pixels par point) pour chaque
/// « dp » de l'écran (1/160 de pouce), il fait environ 7 mm (20 × 2,2 dp ≈ 44 dp ≈ 7 mm).
const ECHELLE_PAR_DP: f32 = 2.2;
/// Hauteur des menus en points (celle que `menu::Ctx` leur garantit).
pub const HAUTEUR: f32 = 300.0;
/// Un doigt qui a glissé de plus de tant de dp, surtout de haut en bas, fait défiler (en deçà :
/// une tape, qui clique).
const SEUIL_DP: f32 = 10.0;

/// La toile sert-elle ? Sur téléphone ; sur PC, pour les essais (`MINELIB_TELEPHONE`).
pub fn active() -> bool {
    minelib_platform::MOBILE || std::env::var_os("MINELIB_TELEPHONE").is_some()
}

/// Pixels par « dp » de l'écran (`minelib_platform::density`).
pub fn densite() -> f32 {
    minelib_platform::density()
}

/// Essais : un écran qui s'ouvre sur la toile y est déjà défilé de tant (0 : en haut, 1 : en
/// bas ; `MINELIB_DEFILE`).
pub fn essai_defile() -> f32 {
    std::env::var("MINELIB_DEFILE")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .map_or(0.0, |f| f.clamp(0.0, 1.0))
}

/// L'échelle des menus sur cet écran (`densite` : pixels par dp ; `w`, `h` : pixels du menu ;
/// `largeur_min` : points qu'il lui faut en largeur), si elle est plus grande que celle qu'ils
/// ont sans toile (`None` sinon : rien ne change, comme sur une tablette ou un PC).
pub fn echelle(densite: f32, w: f32, h: f32, largeur_min: f32) -> Option<f32> {
    let sans = (h / HAUTEUR).floor().max(1.0);
    let voulue = (ECHELLE_PAR_DP * densite).round().min(8.0);
    let p = voulue.min((w / largeur_min.max(1.0)).floor());
    (p > sans).then_some(p)
}

/// Un doigt posé plus longtemps que ça sans glisser clique (son appui part) : comme sur un
/// iPhone, un doigt qui se pose sur un bouton ne l'appuie pas tout de suite, au cas où il
/// glisserait pour faire défiler (un curseur qu'on fait défiler ne saute pas sous le doigt).
const APPUI_LONG_S: f32 = 0.15;

/// Ce que devient le clic gauche à cette image (le premier doigt fait la souris dans les menus).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Clic {
    /// Rien à changer (aucun doigt, ou son appui est déjà parti : un curseur qu'on fait glisser).
    Normal,
    /// Le doigt est posé et on ne sait pas encore s'il va faire défiler, ou il fait défiler :
    /// son appui est retenu, rien ne clique.
    Retenu,
    /// Il ne fait pas défiler (il glisse de côté, ou reste posé) : son appui part maintenant, là
    /// où il s'est posé (pixels de l'écran).
    Appui((f32, f32)),
    /// Il s'est levé avant qu'on le sache : une tape, son appui et son relâcher partent à cette
    /// image, là où il s'est posé.
    Tape((f32, f32)),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Etat {
    /// Posé, pas encore assez glissé.
    Attente,
    /// Il fait défiler (la toile ou une liste).
    Defile,
    /// Son appui est parti (`long` : parce qu'il est resté posé ; il peut encore se mettre à
    /// faire défiler).
    Clique { long: bool },
}

#[derive(Clone, Copy, Debug)]
struct Doigt {
    id: u64,
    depart: (f32, f32),
    avant: (f32, f32),
    pose: f32,
    etat: Etat,
}

/// Ce que font les doigts à cette image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Image {
    pub clic: Clic,
    /// Le glissé à donner à la liste sous le doigt (pixels, vers le bas positif : le contenu
    /// suit le doigt).
    pub liste: f32,
}

/// Le défilement d'une toile au doigt.
#[derive(Default, Debug)]
pub struct Defilement {
    /// Défilement (pixels vers le bas, de 0 à `plage`).
    pub defile: f32,
    /// Ce qui dépasse de l'écran (pixels).
    pub plage: f32,
    doigt: Option<Doigt>,
}

impl Defilement {
    /// Repart d'en haut (un autre écran).
    pub fn repart(&mut self) {
        self.defile = 0.0;
    }

    /// Les doigts de cette image (`densite` : pixels par dp ; `plage` : ce qui dépasse de
    /// l'écran ; `sous` : la liste sous le doigt à l'image d'avant, peut-elle défiler vers le
    /// haut, vers le bas ; `maintenant` : l'heure du jeu, en secondes).
    pub fn doigts(
        &mut self,
        doigts: &[Finger],
        densite: f32,
        plage: f32,
        sous: Option<(bool, bool)>,
        maintenant: f32,
    ) -> Image {
        self.plage = plage.max(0.0);
        let seuil = SEUIL_DP * densite.max(0.5);
        let mut image = Image {
            clic: Clic::Normal,
            liste: 0.0,
        };
        for d in doigts {
            match d.phase {
                FingerPhase::Down => {
                    if self.doigt.is_none() {
                        self.doigt = Some(Doigt {
                            id: d.id,
                            depart: d.pos,
                            avant: d.pos,
                            pose: maintenant,
                            etat: Etat::Attente,
                        });
                    }
                }
                FingerPhase::Move => {
                    let Some(f) = self.doigt.as_mut().filter(|f| f.id == d.id) else {
                        continue;
                    };
                    let (tx, ty) = (d.pos.0 - f.depart.0, d.pos.1 - f.depart.1);
                    let peut = self.plage > 0.0 || sous.is_some();
                    match f.etat {
                        Etat::Attente if ty.abs() > seuil && ty.abs() >= tx.abs() && peut => {
                            f.etat = Etat::Defile;
                            // Le glissé compte depuis le poser (pas de saut au seuil).
                            f.avant = f.depart;
                        }
                        Etat::Attente if tx.abs() > seuil || ty.abs() > seuil => {
                            f.etat = Etat::Clique { long: false };
                            image.clic = Clic::Appui(f.depart);
                        }
                        // Resté posé, puis il glisse franchement de haut en bas : il fait
                        // défiler, son appui ne clique plus rien.
                        Etat::Clique { long: true }
                            if ty.abs() > 1.5 * seuil && ty.abs() > 2.0 * tx.abs() && peut =>
                        {
                            f.etat = Etat::Defile;
                            f.avant = f.depart;
                        }
                        _ => {}
                    }
                    if f.etat == Etat::Defile {
                        let dy = d.pos.1 - f.avant.1;
                        // La liste sous le doigt d'abord, tant qu'elle peut aller dans ce sens ;
                        // sinon la toile.
                        let liste =
                            sous.is_some_and(|(haut, bas)| if dy > 0.0 { haut } else { bas });
                        if liste {
                            image.liste += dy;
                        } else {
                            self.defile = (self.defile - dy).clamp(0.0, self.plage);
                        }
                    }
                    f.avant = d.pos;
                }
                FingerPhase::Up | FingerPhase::Cancel => {
                    let Some(f) = self.doigt.filter(|f| f.id == d.id) else {
                        continue;
                    };
                    image.clic = match f.etat {
                        Etat::Attente if d.phase == FingerPhase::Up => Clic::Tape(f.depart),
                        Etat::Clique { .. } => Clic::Normal,
                        _ => Clic::Retenu,
                    };
                    self.doigt = None;
                }
            }
        }
        if let Some(f) = &mut self.doigt {
            match f.etat {
                Etat::Attente if maintenant - f.pose >= APPUI_LONG_S => {
                    f.etat = Etat::Clique { long: true };
                    image.clic = Clic::Appui(f.depart);
                }
                Etat::Attente | Etat::Defile => image.clic = Clic::Retenu,
                Etat::Clique { .. } => {}
            }
        }
        self.defile = self.defile.clamp(0.0, self.plage);
        image
    }

    /// La molette (ou le stick droit d'une manette, ou deux doigts) hors d'une liste : la toile
    /// défile de `pas` pixels par cran (crans positifs : vers le haut).
    pub fn molette(&mut self, crans: f32, pas: f32) {
        self.defile = (self.defile - crans * pas).clamp(0.0, self.plage);
    }

    /// La barre qui dit où l'on est dans la toile (x, y, largeur, hauteur, en pixels de
    /// l'écran), sur un écran de `w` × `h` pixels pour une toile de `hv` pixels de haut ; rien si
    /// tout tient.
    pub fn barre(&self, w: f32, h: f32, hv: f32, densite: f32) -> Option<[f32; 4]> {
        if self.plage <= 0.0 || hv <= h {
            return None;
        }
        let large = (3.0 * densite).max(2.0);
        let haut = (h * h / hv).max(24.0 * densite.max(0.5));
        let y = (h - haut) * (self.defile / self.plage);
        Some([w - large - 2.0 * densite, y, large, haut])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doigt(id: u64, phase: FingerPhase, pos: (f32, f32)) -> Finger {
        Finger { id, phase, pos }
    }

    /// L'échelle vient de la taille réelle de l'écran : un iPhone 13 en paysage (460 points par
    /// pouce, 3 pixels par point d'iPhone, 1 107 pixels de haut dans les bords sûrs) et un
    /// téléphone Android (2,625 pixels par dp) passent de 3 à 6 ou 7 pixels par point de menu ;
    /// une tablette ou un PC ne changent pas.
    #[test]
    fn l_echelle_vient_de_la_taille_de_l_ecran() {
        assert_eq!(echelle(3.0, 2250.0, 1107.0, 360.0), Some(6.0));
        assert_eq!(echelle(2.625, 2300.0, 1017.0, 360.0), Some(6.0));
        // Un menu trop large pour 6 : l'échelle descend juste assez.
        assert_eq!(echelle(3.0, 2250.0, 1107.0, 520.0), Some(4.0));
        // Il ne tiendrait qu'à l'échelle d'avant : rien ne change.
        assert_eq!(echelle(3.0, 2250.0, 1107.0, 700.0), None);
        // Une tablette (2 pixels par dp, 1 200 de haut) : 4 = floor(1200 / 300), rien à gagner.
        assert_eq!(echelle(2.0, 1920.0, 1200.0, 360.0), None);
        // Un PC (1 pixel par dp) : rien.
        assert_eq!(echelle(1.0, 1920.0, 1080.0, 360.0), None);
        // Un bouton de 20 points à 6 pixels par point, à 460 points par pouce : environ 6,6 mm.
        let mm = 20.0 * 6.0 / (460.0 / 25.4);
        assert!((6.0..8.0).contains(&mm), "{mm}");
    }

    /// Un glissé vers le haut fait défiler, et ne clique rien ; une tape clique là où le doigt
    /// s'est posé ; un glissé de côté (un curseur à faire glisser) ne fait pas défiler, son
    /// appui part ; le défilement reste dans la toile.
    #[test]
    fn un_doigt_fait_defiler_la_toile() {
        let mut d = Defilement::default();
        let plage = 700.0;
        let mut t = 0.0;
        let mut image = |d: &mut Defilement, doigts: &[Finger]| {
            t += 0.016;
            d.doigts(doigts, 3.0, plage, None, t)
        };
        // Une tape : l'appui attend le lever, puis part avec lui, là où le doigt s'est posé.
        let i = image(&mut d, &[doigt(1, FingerPhase::Down, (500.0, 800.0))]);
        assert_eq!(i.clic, Clic::Retenu);
        let i = image(&mut d, &[doigt(1, FingerPhase::Move, (503.0, 795.0))]);
        assert_eq!(i.clic, Clic::Retenu);
        let i = image(&mut d, &[doigt(1, FingerPhase::Up, (503.0, 795.0))]);
        assert_eq!(i.clic, Clic::Tape((500.0, 800.0)));
        assert_eq!(d.defile, 0.0);
        assert_eq!(image(&mut d, &[]).clic, Clic::Normal);
        // Un glissé vers le haut de 300 pixels : la toile descend de 300 ; rien ne clique.
        image(&mut d, &[doigt(2, FingerPhase::Down, (500.0, 900.0))]);
        let i = image(&mut d, &[doigt(2, FingerPhase::Move, (502.0, 750.0))]);
        assert_eq!(i.clic, Clic::Retenu);
        image(&mut d, &[doigt(2, FingerPhase::Move, (502.0, 600.0))]);
        assert_eq!(d.defile, 300.0);
        assert_eq!(image(&mut d, &[]).clic, Clic::Retenu, "toujours posé");
        let i = image(&mut d, &[doigt(2, FingerPhase::Up, (502.0, 600.0))]);
        assert_eq!(i.clic, Clic::Retenu, "son lever ne clique pas");
        assert_eq!(image(&mut d, &[]).clic, Clic::Normal);
        // Jamais au-delà de la toile.
        image(&mut d, &[doigt(3, FingerPhase::Down, (500.0, 1000.0))]);
        image(&mut d, &[doigt(3, FingerPhase::Move, (500.0, 0.0))]);
        assert_eq!(d.defile, plage);
        image(&mut d, &[doigt(3, FingerPhase::Move, (500.0, 2000.0))]);
        assert_eq!(d.defile, 0.0);
        image(&mut d, &[doigt(3, FingerPhase::Up, (500.0, 2000.0))]);
        // De côté : pas un défilement ; l'appui part là où le doigt s'est posé, et la suite est
        // celle d'un clic tenu (le curseur glisse), jusqu'au lever.
        image(&mut d, &[doigt(4, FingerPhase::Down, (500.0, 500.0))]);
        let i = image(&mut d, &[doigt(4, FingerPhase::Move, (800.0, 520.0))]);
        assert_eq!(i.clic, Clic::Appui((500.0, 500.0)));
        let i = image(&mut d, &[doigt(4, FingerPhase::Move, (850.0, 700.0))]);
        assert_eq!(i.clic, Clic::Normal);
        assert_eq!(d.defile, 0.0);
        let i = image(&mut d, &[doigt(4, FingerPhase::Up, (850.0, 700.0))]);
        assert_eq!(i.clic, Clic::Normal);
    }

    /// Un doigt resté posé clique (son appui part) ; s'il glisse ensuite franchement de haut en
    /// bas, il fait défiler quand même, et son lever ne clique pas.
    #[test]
    fn un_doigt_reste_pose_clique() {
        let mut d = Defilement::default();
        d.doigts(
            &[doigt(1, FingerPhase::Down, (500.0, 800.0))],
            3.0,
            700.0,
            None,
            1.0,
        );
        assert_eq!(d.doigts(&[], 3.0, 700.0, None, 1.1).clic, Clic::Retenu);
        assert_eq!(
            d.doigts(&[], 3.0, 700.0, None, 1.2).clic,
            Clic::Appui((500.0, 800.0))
        );
        assert_eq!(d.doigts(&[], 3.0, 700.0, None, 1.3).clic, Clic::Normal);
        let i = d.doigts(
            &[doigt(1, FingerPhase::Move, (500.0, 600.0))],
            3.0,
            700.0,
            None,
            1.4,
        );
        assert_eq!(i.clic, Clic::Retenu);
        assert_eq!(d.defile, 200.0);
        let i = d.doigts(
            &[doigt(1, FingerPhase::Up, (500.0, 600.0))],
            3.0,
            700.0,
            None,
            1.5,
        );
        assert_eq!(i.clic, Clic::Retenu);
    }

    /// Sur une liste qui peut défiler dans ce sens, le glissé va à la liste ; à son bout, à la
    /// toile. Quand rien ne peut défiler, un glissé de haut en bas est un clic tenu.
    #[test]
    fn la_liste_sous_le_doigt_d_abord() {
        let mut d = Defilement::default();
        let sous = Some((false, true));
        d.doigts(
            &[doigt(1, FingerPhase::Down, (500.0, 800.0))],
            3.0,
            700.0,
            sous,
            0.0,
        );
        let i = d.doigts(
            &[doigt(1, FingerPhase::Move, (500.0, 700.0))],
            3.0,
            700.0,
            sous,
            0.01,
        );
        assert_eq!((i.liste, d.defile), (-100.0, 0.0));
        // La liste est au bout : la toile prend la suite.
        let bout = Some((true, false));
        let i = d.doigts(
            &[doigt(1, FingerPhase::Move, (500.0, 650.0))],
            3.0,
            700.0,
            bout,
            0.02,
        );
        assert_eq!((i.liste, d.defile), (0.0, 50.0));
        // Vers le bas : la liste remonte.
        let i = d.doigts(
            &[doigt(1, FingerPhase::Move, (500.0, 690.0))],
            3.0,
            700.0,
            bout,
            0.03,
        );
        assert_eq!((i.liste, d.defile), (40.0, 50.0));
        d.doigts(
            &[doigt(1, FingerPhase::Up, (500.0, 690.0))],
            3.0,
            700.0,
            bout,
            0.04,
        );
        // Rien ne peut défiler : un glissé de haut en bas fait partir l'appui.
        let mut e = Defilement::default();
        e.doigts(
            &[doigt(5, FingerPhase::Down, (500.0, 900.0))],
            3.0,
            0.0,
            None,
            0.0,
        );
        let i = e.doigts(
            &[doigt(5, FingerPhase::Move, (500.0, 300.0))],
            3.0,
            0.0,
            None,
            0.01,
        );
        assert_eq!(i.clic, Clic::Appui((500.0, 900.0)));
        assert_eq!(e.barre(2000.0, 1000.0, 1000.0, 3.0), None);
        // La molette, hors d'une liste.
        let mut m = Defilement {
            plage: 500.0,
            ..Default::default()
        };
        m.molette(-2.0, 100.0);
        assert_eq!(m.defile, 200.0);
        m.molette(5.0, 100.0);
        assert_eq!(m.defile, 0.0);
    }

    /// La barre dit où l'on est : en haut au début, en bas à la fin, de la taille de ce qui se
    /// voit.
    #[test]
    fn la_barre_dit_ou_l_on_est() {
        let mut d = Defilement {
            plage: 800.0,
            ..Default::default()
        };
        let [x, y, l, h] = d.barre(2000.0, 1000.0, 1800.0, 3.0).unwrap();
        assert!(x + l < 2000.0 && y == 0.0);
        assert!((h - 1000.0 * 1000.0 / 1800.0).abs() < 1.0);
        d.defile = 800.0;
        let [_, y2, _, h2] = d.barre(2000.0, 1000.0, 1800.0, 3.0).unwrap();
        assert!((y2 + h2 - 1000.0).abs() < 1e-3);
    }
}
