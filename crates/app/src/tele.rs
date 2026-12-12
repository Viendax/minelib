//! (v492) La télé en plein écran, et les coups qu'on lui donne, tels que Viendax les a demandés
//! le 12 décembre : « Sur l'écran, sur clavier souris, quoi qu'il arrive le clic gauche reste
//! le clic pour cliquer. Si le clic pour casser est sur la souris, il devient quoi qu'il arrive
//! clic droit. Il faut taper une fois pour mettre la vidéo en plein écran, une autre fois pour
//! sortir, 3 fois pour casser (si on tape une fois ou 2, affiche un message en bas : taper 3
//! fois pour casser). Si on prend un dégât, ça nous sort instant de la télé plein écran » ;
//! « on doit pouvoir ouvrir le tchat en plein écran, pas visible de base, et les boutons sur
//! tactile doivent se cacher si on ne touche pas l'écran » ; « un bouton donc pour mettre
//! l'écran en plein écran sur mobile » ; « le navigateur passe en mode clavier souris sur PC en
//! plein écran : on peut bien copier, sélectionner du texte… » ; « Échap pour sortir, non :
//! seulement un clic droit ; Échap sert pour sortir du plein écran dans une vidéo, par
//! exemple : tu la laisses au navigateur ».
//!
//! Le plein écran n'est pas une autre image : la caméra du jeu se met en face de l'écran, à la
//! distance où il remplit juste la fenêtre (`camera`), et des bandes noires couvrent ce qui
//! dépasse quand la fenêtre n'a pas sa forme (`cadre`). La souris, libre, est celle de la page
//! (`point`) : clic, glisser pour sélectionner, molette ; le clavier y fait ses raccourcis
//! (Ctrl + C…). Ce module tient ce qui se compte sans le jeu ; le reste est dans
//! `Session::update_screens`.

use glam::{Mat4, Vec3};
use minelib_render::ScreenAnchor;

/// Deux coups à moins de tant de secondes l'un de l'autre se suivent (« 3 fois pour casser »).
/// (v502) Un coup seul n'ouvre le plein écran qu'une fois ce temps passé sans autre coup :
/// court, pour que le plein écran ne se fasse pas attendre, assez pour taper trois fois.
pub const COUPS_S: f32 = 0.45;
/// « Tape 3 fois pour casser » reste tant de secondes en bas de l'écran.
pub const MOT_S: f32 = 3.0;
/// Au doigt, les boutons du plein écran restent tant de secondes après le dernier doigt posé.
pub const BOUTONS_S: f32 = 3.0;
/// Champ de vision vertical de la caméra du plein écran (degrés). Très large : la caméra est
/// tout près de l'écran (20 cm d'un écran normal, 1,6 bloc d'un écran géant), rien ne passe
/// devant ; un plan vu de face n'est pas déformé, quel que soit le champ.
pub const FOV: f32 = 160.0;

/// Les coups donnés de suite à un écran.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coups {
    /// L'écran tapé.
    pub ecran: u32,
    /// Combien de coups de suite (1 ou 2).
    pub n: u8,
    /// Secondes depuis le dernier.
    pub depuis: f32,
    /// (v502) Le premier coup est tombé sur la face de l'écran (pas sur son bord) : seul,
    /// il ouvre le plein écran.
    pub face: bool,
}

/// Ce que fait un coup donné à un écran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Geste {
    /// (v502) Le premier coup, ou le deuxième : « Tape 3 fois pour casser », en bas ; rien
    /// d'autre tant que la série n'est pas finie (`passe` : un coup seul ouvre alors le plein
    /// écran). Avant, le premier coup ouvrait le plein écran tout de suite, et le deuxième le
    /// refermait : impossible de taper trois fois sans passer en plein écran.
    Compte,
    /// Le troisième de suite : l'écran est cassé.
    Casse,
    /// (v502) En plein écran : on en sort. Ce coup ne compte pas pour casser, et la série
    /// repart de zéro (« le fait que j'ai été dans l'écran a compté, il n'aurait pas dû »).
    Sortie,
}

/// Un coup de plus sur l'écran `id` ; `plein` : on est dans son plein écran ; `face` : le coup
/// tombe sur la face de l'écran.
pub fn coup(coups: &mut Option<Coups>, id: u32, plein: bool, face: bool) -> Geste {
    if plein {
        *coups = None;
        return Geste::Sortie;
    }
    let (n, face) = match *coups {
        Some(c) if c.ecran == id && c.depuis <= COUPS_S => (c.n + 1, c.face),
        _ => (1, face),
    };
    if n >= 3 {
        *coups = None;
        Geste::Casse
    } else {
        *coups = Some(Coups {
            ecran: id,
            n,
            depuis: 0.0,
            face,
        });
        Geste::Compte
    }
}

/// Le temps passe : une série finie ne compte plus. Finie après un seul coup sur la face d'un
/// écran : son plein écran s'ouvre (rendu ici : l'écran). Après deux coups : rien.
pub fn passe(coups: &mut Option<Coups>, dt: f32) -> Option<u32> {
    let c = coups.as_mut()?;
    c.depuis += dt;
    if c.depuis <= COUPS_S {
        return None;
    }
    let plein = (c.n == 1 && c.face).then_some(c.ecran);
    *coups = None;
    plein
}

/// La place de l'écran, de forme `forme` (largeur / hauteur), dans une fenêtre de `size`
/// pixels : le plus grand possible, centré (x, y, largeur, hauteur). Le reste : des bandes
/// noires.
pub fn cadre(size: (f32, f32), forme: f32) -> [f32; 4] {
    let (w, h) = (size.0.max(1.0), size.1.max(1.0));
    let forme = forme.max(1e-3);
    if w / h >= forme {
        let l = h * forme;
        [(w - l) / 2.0, 0.0, l, h]
    } else {
        let haut = w / forme;
        [0.0, (h - haut) / 2.0, w, haut]
    }
}

/// Le point de la page (0 à 1, depuis son coin en haut à gauche) sous le curseur `pos`, et s'il
/// est bien sur l'écran ; dans une bande noire : le point du bord le plus proche, et `false`
/// (un clic là n'est pas pour la page).
pub fn point(cadre: [f32; 4], pos: (f32, f32)) -> ([f32; 2], bool) {
    let u = (pos.0 - cadre[0]) / cadre[2].max(1.0);
    let v = (pos.1 - cadre[1]) / cadre[3].max(1.0);
    let dedans = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
    ([u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)], dedans)
}

/// Le même point pour le volet de l'écran, qui s'ouvre quand le regard entre par le bord
/// gauche (`screen::Panneau`) : pas ramené dans la page, et le curseur collé au bord gauche de
/// la fenêtre (ou sur la bande de gauche) est « sorti » par la gauche ; y revenir ouvre le
/// volet (« en allant tout à gauche de l'écran, collé au bord »).
pub fn rayon(cadre: [f32; 4], pos: (f32, f32)) -> [f32; 2] {
    let u = (pos.0 - cadre[0]) / cadre[2].max(1.0);
    let v = (pos.1 - cadre[1]) / cadre[3].max(1.0);
    if pos.0 <= cadre[0] + 2.0 {
        [u.min(-0.02), v]
    } else {
        [u, v]
    }
}

/// La caméra du plein écran pour l'écran posé en `a`, dans une fenêtre de rapport `aspect`
/// (largeur / hauteur), avec le champ de vision `FOV` : en face du milieu de l'écran, à la
/// distance où il tient juste dans l'image (là où le dit `cadre`). Rend sa place, sa vue et
/// la direction où elle regarde.
pub fn camera(a: &ScreenAnchor, aspect: f32) -> (Vec3, Mat4, Vec3) {
    let (c, r, u) = (Vec3::from(a.center), Vec3::from(a.right), Vec3::from(a.up));
    // (Vers le spectateur : voir `screen::ray_uv`.)
    let n = r.cross(u).normalize_or_zero();
    let t = (FOV.to_radians() / 2.0).tan();
    // À la distance d, l'image montre d·t de demi-hauteur et d·t·aspect de demi-largeur.
    let demi = (a.size[1] / 2.0).max(a.size[0] / 2.0 / aspect.max(1e-3));
    let eye = c + n * (demi / t);
    (eye, Mat4::look_to_rh(eye, -n, u), -n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// « Il faut taper une fois pour mettre la vidéo en plein écran, une autre fois pour sortir,
    /// 3 fois pour casser » ; (v502) « j'ai cassé l'écran en tapant 3 fois : le fait que j'ai
    /// été dans l'écran a compté, il n'aurait pas dû ; et j'arrive pas à taper 3 fois sans qu'il
    /// me mette en grand écran ». Trois coups de suite cassent sans passer en plein écran ; un
    /// coup seul l'ouvre une fois la série finie ; en plein écran, un coup en sort et ne compte
    /// pas ; des coups espacés ne cassent jamais ; un autre écran repart de un.
    #[test]
    fn trois_coups_de_suite_cassent_un_seul_ouvre_le_plein_ecran() {
        let mut c = None;
        // Trois coups rapides : cassé, sans jamais ouvrir le plein écran.
        assert_eq!(coup(&mut c, 7, false, true), Geste::Compte);
        assert_eq!(passe(&mut c, 0.2), None);
        assert_eq!(coup(&mut c, 7, false, true), Geste::Compte);
        assert_eq!(passe(&mut c, 0.2), None);
        assert_eq!(coup(&mut c, 7, false, true), Geste::Casse);
        assert_eq!(c, None, "après la casse, on repart de zéro");
        // Un coup seul : le plein écran s'ouvre quand la série est finie.
        assert_eq!(coup(&mut c, 7, false, true), Geste::Compte);
        assert_eq!(passe(&mut c, 0.2), None);
        assert_eq!(passe(&mut c, COUPS_S), Some(7));
        assert_eq!(c, None);
        // Sur le bord de l'écran (pas sur sa face) : pas de plein écran.
        coup(&mut c, 7, false, false);
        assert_eq!(passe(&mut c, COUPS_S + 0.1), None);
        // En plein écran : un coup en sort, et ne compte pas. Deux coups ensuite ne cassent
        // pas (avant : la sortie comptait, et le coup d'après cassait).
        assert_eq!(coup(&mut c, 7, true, true), Geste::Sortie);
        assert_eq!(c, None);
        assert_eq!(coup(&mut c, 7, false, true), Geste::Compte);
        assert_eq!(coup(&mut c, 7, false, true), Geste::Compte);
        // Deux coups puis plus rien : ni plein écran, ni casse.
        assert_eq!(passe(&mut c, COUPS_S + 0.1), None);
        // Des coups espacés : un plein écran à chaque fois, jamais de casse.
        for _ in 0..4 {
            assert_eq!(coup(&mut c, 7, false, true), Geste::Compte);
            assert_eq!(passe(&mut c, COUPS_S + 0.1), Some(7));
        }
        // Un coup sur un autre écran ne finit pas la série du premier : il en commence une.
        coup(&mut c, 7, false, true);
        passe(&mut c, 0.1);
        assert_eq!(coup(&mut c, 8, false, true), Geste::Compte);
        assert_eq!(c.map(|c| (c.ecran, c.n)), Some((8, 1)));
    }

    /// L'écran prend toute la fenêtre quand elle a sa forme ; sinon des bandes, de côté ou en
    /// haut et en bas ; le curseur donne le point de la page, et dit quand il est sur une bande.
    #[test]
    fn l_ecran_tient_dans_la_fenetre_et_le_curseur_est_celui_de_la_page() {
        let forme = 16.0 / 9.0;
        assert_eq!(cadre((1920.0, 1080.0), forme), [0.0, 0.0, 1920.0, 1080.0]);
        // Un téléphone, plus large : des bandes de côté.
        let c = cadre((2400.0, 1080.0), forme);
        assert_eq!(c, [240.0, 0.0, 1920.0, 1080.0]);
        // Une fenêtre plus carrée : des bandes en haut et en bas.
        let c2 = cadre((1280.0, 1024.0), forme);
        assert_eq!(c2, [0.0, 152.0, 1280.0, 720.0]);
        assert_eq!(point(c, (240.0, 0.0)), ([0.0, 0.0], true));
        assert_eq!(point(c, (1200.0, 540.0)), ([0.5, 0.5], true));
        assert_eq!(point(c, (2160.0, 1080.0)), ([1.0, 1.0], true));
        // Sur une bande : au bord, et pas « dedans ».
        assert_eq!(point(c, (100.0, 540.0)), ([0.0, 0.5], false));
        assert_eq!(point(c2, (640.0, 1000.0)), ([0.5, 1.0], false));
        // Pour le volet : collé au bord gauche (ou sur la bande de gauche), le curseur est
        // sorti par la gauche ; un peu plus loin, il est revenu sur l'écran.
        let plein = cadre((1920.0, 1080.0), forme);
        assert!(rayon(plein, (0.0, 500.0))[0] < 0.0 && rayon(plein, (1.0, 500.0))[0] < 0.0);
        assert!(rayon(plein, (40.0, 500.0))[0] > 0.0);
        assert!(rayon(c, (100.0, 500.0))[0] < 0.0 && rayon(c, (300.0, 540.0))[0] > 0.0);
        assert!((rayon(plein, (960.0, 540.0))[1] - 0.5).abs() < 1e-6);
    }

    /// La caméra du plein écran montre l'écran exactement là où `cadre` le dit, pour toutes les
    /// tailles d'écran et toutes les formes de fenêtre, et le regarde de face.
    #[test]
    fn la_camera_montre_l_ecran_la_ou_le_cadre_le_dit() {
        for (largeur, hauteur) in [(2.0, 1.125), (4.0, 2.25), (8.0, 4.5), (32.0, 18.0)] {
            for size in [
                (1920.0, 1080.0),
                (2400.0, 1080.0),
                (1280.0, 1024.0),
                (800.0, 1400.0),
            ] {
                // Un écran sur un mur qui regarde vers +X.
                let a = ScreenAnchor {
                    center: [10.0, 70.0, -4.0],
                    right: [0.0, 0.0, -1.0],
                    up: [0.0, 1.0, 0.0],
                    size: [largeur, hauteur],
                    reveal: [0.0; 2],
                    cursor: [0.0; 4],
                    ripple: [0.0; 4],
                };
                let aspect = size.0 / size.1;
                let (eye, view, dir) = camera(&a, aspect);
                assert!(
                    (dir - Vec3::NEG_X).length() < 1e-5,
                    "elle regarde l'écran de face"
                );
                assert!(eye.x > 10.0, "devant l'écran, pas derrière");
                let proj = Mat4::perspective_rh(FOV.to_radians(), aspect, 0.01, 1000.0);
                let vers = |uv: [f32; 2]| {
                    let p = Vec3::from(a.center)
                        + Vec3::from(a.right) * ((uv[0] - 0.5) * largeur)
                        + Vec3::from(a.up) * ((0.5 - uv[1]) * hauteur);
                    let c = proj * view * p.extend(1.0);
                    (
                        (c.x / c.w * 0.5 + 0.5) * size.0,
                        (0.5 - c.y / c.w * 0.5) * size.1,
                    )
                };
                let c = cadre(size, largeur / hauteur);
                for (uv, attendu) in [
                    ([0.0, 0.0], (c[0], c[1])),
                    ([1.0, 1.0], (c[0] + c[2], c[1] + c[3])),
                    ([0.5, 0.5], (c[0] + c[2] / 2.0, c[1] + c[3] / 2.0)),
                    ([0.25, 0.75], (c[0] + c[2] * 0.25, c[1] + c[3] * 0.75)),
                ] {
                    let p = vers(uv);
                    assert!(
                        (p.0 - attendu.0).abs() < 0.5 && (p.1 - attendu.1).abs() < 0.5,
                        "écran {largeur}×{hauteur}, fenêtre {size:?}, point {uv:?} : {p:?} au lieu de {attendu:?}"
                    );
                    // Et le curseur posé là redonne ce point de la page.
                    let (retour, dedans) = point(c, p);
                    assert!(dedans || uv[0] == 0.0 || uv[0] == 1.0);
                    assert!((retour[0] - uv[0]).abs() < 1e-3 && (retour[1] - uv[1]).abs() < 1e-3);
                }
            }
        }
    }
}
