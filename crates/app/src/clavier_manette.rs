//! (v520) Le clavier à l'écran de la manette, sur PC : « Manette sur PC : un clavier à l'écran
//! pour écrire » (la liste des trous du 12 décembre, 23 h 21). Quand un champ de texte a la main
//! (le tchat, un nom, une adresse, une recherche…) et qu'on joue à la manette, il s'ouvre en bas
//! de l'écran, et ce qui est au-dessus remonte pour que le champ reste visible : les flèches ou
//! le stick gauche choisissent une touche, A l'écrit ; X efface, Y met une espace, LB et RB
//! déplacent le curseur dans le texte, LT passe aux majuscules, RT aux symboles, Menu valide
//! (Entrée), B le ferme (cliquer de nouveau sur un champ le rouvre). Ce qu'il écrit passe par
//! les entrées de l'image, comme un vrai clavier. Les touches suivent l'AZERTY, accents compris.
//! Sur téléphone, c'est le clavier du système.

use minelib_platform::{Input, KeyCode, PadButton as B, PadKind};
use minelib_render::Ui;

/// Les rangées des lettres (onze touches chacune), puis la rangée des touches larges.
const LETTRES: [&str; 4] = ["1234567890-", "azertyuiopé", "qsdfghjklmè", "wxcvbn,.'àç"];
/// Les mêmes rangées, aux symboles (RT, ou la touche « ?123 »).
const SYMBOLES: [&str; 4] = ["!?@#$%&*()_", "+=/\\:;\"<>[]", "{}|~^`£§°²µ", "ùêîôûëïüâöñ"];
/// Le nombre de colonnes de chaque rangée.
const COLONNES: usize = 11;
/// La rangée du bas : chaque touche, sa première colonne et sa largeur (en colonnes).
const BAS: [(Large, usize, usize); 5] = [
    (Large::Maj, 0, 2),
    (Large::Symboles, 2, 2),
    (Large::Espace, 4, 3),
    (Large::Effacer, 7, 2),
    (Large::Entree, 9, 2),
];
/// Les lignes de l'aide, au-dessus des touches.
const AIDE_LIGNES: usize = 3;
/// Le stick gauche poussé de plus de tant : il choisit la touche d'à côté.
const POUSSE: f32 = 0.5;
/// Stick tenu poussé (ou X tenu) : la première répétition après tant de secondes, puis une
/// tous les tant.
const PREMIERE_S: f32 = 0.4;
const REPETE_S: f32 = 0.12;
const EFFACE_S: f32 = 0.07;

/// Une touche large de la rangée du bas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Large {
    Maj,
    Symboles,
    Espace,
    Effacer,
    Entree,
}

/// Une touche du clavier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Touche {
    Car(char),
    Large(Large),
}

/// Le clavier à l'écran de la manette (voir le haut du module).
#[derive(Default)]
pub struct ClavierManette {
    /// Montré à cette image.
    ouvert: bool,
    /// Fermé par B : il ne revient qu'à un clic sur un champ, ou au prochain champ.
    masque: bool,
    /// La touche choisie : rangée (0 à 4) et colonne (0 à 10).
    rang: usize,
    col: usize,
    maj: bool,
    symboles: bool,
    /// Le stick tenu poussé : de quel côté, et le temps avant la prochaine touche.
    stick: Option<((i32, i32), f32)>,
    /// X tenu : le temps avant le prochain effacement.
    efface: Option<f32>,
}

impl ClavierManette {
    /// Est-il montré à cette image ?
    pub fn ouvert(&self) -> bool {
        self.ouvert
    }

    /// L'image : `voulu`, un champ de texte a voulu le clavier à l'image dessinée ; `clique`,
    /// un champ a été cliqué ; `manette`, on joue à la manette. Ouvert, il prend la manette
    /// (elle ne déplace plus le curseur des menus) et rend les entrées de l'image avec ce qu'il
    /// a écrit ; fermé, `None`.
    pub fn image(
        &mut self,
        input: &Input,
        voulu: bool,
        clique: bool,
        manette: bool,
        dt: f32,
    ) -> Option<Input> {
        if clique || !voulu {
            self.masque = false;
        }
        let pad = input
            .pad
            .as_ref()
            .filter(|_| manette && voulu && !self.masque);
        let Some(pad) = pad.filter(|_| !minelib_platform::MOBILE) else {
            self.ouvert = false;
            self.stick = None;
            self.efface = None;
            return None;
        };
        let mut i = input.clone();
        if !self.ouvert {
            // Il s'ouvre : les boutons déjà enfoncés n'y font rien (le A qui a cliqué le champ).
            self.ouvert = true;
            self.stick = None;
            self.efface = pad.held(B::X).then_some(f32::MAX);
            return Some(i);
        }
        // B le ferme (le menu ne revient pas en arrière pour autant).
        if pad.pressed(B::B) {
            self.masque = true;
            self.ouvert = false;
            return Some(i);
        }
        // Choisir une touche : la croix, ou le stick (qui se répète tenu).
        let mut pas = (0, 0);
        for (b, d) in [
            (B::Haut, (0, -1)),
            (B::Bas, (0, 1)),
            (B::Gauche, (-1, 0)),
            (B::Droite, (1, 0)),
        ] {
            if pad.pressed(b) {
                pas = d;
            }
        }
        let g = crate::manette::stick(pad.left);
        let cote = if g.0.abs().max(g.1.abs()) < POUSSE {
            (0, 0)
        } else if g.0.abs() > g.1.abs() {
            (g.0.signum() as i32, 0)
        } else {
            (0, -(g.1.signum() as i32))
        };
        self.stick = match self.stick {
            _ if cote == (0, 0) => None,
            Some((c, t)) if c == cote => {
                let t = t - dt;
                if t <= 0.0 {
                    pas = cote;
                    Some((c, REPETE_S))
                } else {
                    Some((c, t))
                }
            }
            _ => {
                pas = cote;
                Some((cote, PREMIERE_S))
            }
        };
        self.bouge(pas);
        if pad.pressed(B::A) {
            self.tape(&mut i);
        }
        // X : efface (tenu, il continue).
        self.efface = match self.efface {
            _ if !pad.held(B::X) => None,
            None => {
                i.hold(KeyCode::Backspace, true);
                Some(PREMIERE_S)
            }
            Some(t) if t == f32::MAX => Some(t),
            Some(t) => {
                let t = t - dt;
                if t <= 0.0 {
                    i.hold(KeyCode::Backspace, true);
                    Some(EFFACE_S)
                } else {
                    Some(t)
                }
            }
        };
        if pad.pressed(B::Y) {
            i.text.push(' ');
        }
        if pad.pressed(B::LB) {
            i.hold(KeyCode::ArrowLeft, true);
        }
        if pad.pressed(B::RB) {
            i.hold(KeyCode::ArrowRight, true);
        }
        if pad.pressed(B::LT) {
            self.maj = !self.maj;
        }
        if pad.pressed(B::RT) {
            self.symboles = !self.symboles;
        }
        if pad.pressed(B::Menu) {
            i.hold(KeyCode::Enter, true);
        }
        Some(i)
    }

    /// La touche choisie.
    fn touche(&self) -> Touche {
        touche(self.rang, self.col, self.symboles)
    }

    /// Écrit la touche choisie (A).
    fn tape(&mut self, i: &mut Input) {
        match self.touche() {
            Touche::Car(c) => i.text.push(if self.maj { majuscule(c) } else { c }),
            Touche::Large(Large::Maj) => self.maj = !self.maj,
            Touche::Large(Large::Symboles) => self.symboles = !self.symboles,
            Touche::Large(Large::Espace) => i.text.push(' '),
            Touche::Large(Large::Effacer) => i.hold(KeyCode::Backspace, true),
            Touche::Large(Large::Entree) => i.hold(KeyCode::Enter, true),
        }
    }

    /// Passe à la touche d'à côté (`pas` : colonnes, rangées). Dans la rangée du bas, une touche
    /// large compte pour une ; en montant ou en descendant, on garde la colonne (la touche
    /// large qui la couvre).
    fn bouge(&mut self, pas: (i32, i32)) {
        if pas.1 != 0 {
            self.rang = (self.rang as i32 + pas.1).clamp(0, 4) as usize;
        }
        if pas.0 != 0 {
            if self.rang == 4 {
                let k = large_sous(self.col);
                let k = (k as i32 + pas.0).clamp(0, BAS.len() as i32 - 1) as usize;
                self.col = BAS[k].1;
            } else {
                self.col = (self.col as i32 + pas.0).clamp(0, COLONNES as i32 - 1) as usize;
            }
        }
    }

    /// La hauteur qu'il prend au bas de l'écran (pixels), pour une fenêtre de `size`.
    pub fn hauteur(size: (f32, f32)) -> f32 {
        let d = Disposition::new(size);
        d.h + d.marge
    }

    /// Le dessine, s'il est ouvert, en bas de l'écran : les touches (celle qui est choisie en
    /// clair), et ce que font les boutons, nommés comme sur la manette (`kind`).
    pub fn dessine(&self, ui: &mut Ui, size: (f32, f32), kind: PadKind) {
        if !self.ouvert {
            return;
        }
        let d = Disposition::new(size);
        let s = d.s;
        ui.rect(d.x, d.y, d.w, d.h, [0.04, 0.045, 0.06, 0.94]);
        ui.rect(d.x, d.y, d.w, s, [1.0, 1.0, 1.0, 0.25]);
        // L'aide : trois lignes au plus.
        let n = |b: B| b.label(kind);
        let aide = format!(
            "{} : écrire   {} : effacer   {} : espace   {} {} : curseur   {} : majuscules   {} : \
             symboles   {} : valider   {} : fermer",
            n(B::A),
            n(B::X),
            n(B::Y),
            n(B::LB),
            n(B::RB),
            n(B::LT),
            n(B::RT),
            n(B::Menu),
            n(B::B)
        );
        for (k, l) in crate::menu::wrap(&aide, d.w - 8.0 * s, s)
            .iter()
            .take(AIDE_LIGNES)
            .enumerate()
        {
            let t = crate::menu::fit(l, d.w - 8.0 * s, s);
            let tw = Ui::text_width(&t, s);
            ui.text(
                d.x + (d.w - tw) / 2.0,
                d.y + 4.0 * s + k as f32 * 10.0 * s,
                s,
                [0.78, 0.8, 0.86, 1.0],
                t,
            );
        }
        for rang in 0..5 {
            let cles: Vec<(Touche, usize, usize)> = if rang < 4 {
                (0..COLONNES)
                    .map(|c| (touche(rang, c, self.symboles), c, 1))
                    .collect()
            } else {
                BAS.iter()
                    .map(|&(l, c, w)| (Touche::Large(l), c, w))
                    .collect()
            };
            for (t, col, larg) in cles {
                let [x, y, w, h] = d.case(rang, col, larg);
                let choisie = rang == self.rang
                    && if rang == 4 {
                        large_sous(self.col) == large_sous(col)
                    } else {
                        col == self.col
                    };
                let actif = matches!(
                    (t, self.maj, self.symboles),
                    (Touche::Large(Large::Maj), true, _)
                        | (Touche::Large(Large::Symboles), _, true)
                );
                let fond = if choisie {
                    [0.95, 0.8, 0.25, 0.95]
                } else if actif {
                    [0.3, 0.55, 0.35, 0.95]
                } else {
                    [0.16, 0.17, 0.21, 0.95]
                };
                ui.rect(x, y, w, h, fond);
                let nom = match t {
                    Touche::Car(c) => {
                        if self.maj {
                            majuscule(c).to_string()
                        } else {
                            c.to_string()
                        }
                    }
                    Touche::Large(Large::Maj) => "Maj".into(),
                    Touche::Large(Large::Symboles) if self.symboles => "abc".into(),
                    Touche::Large(Large::Symboles) => "?123".into(),
                    Touche::Large(Large::Espace) => "Espace".into(),
                    Touche::Large(Large::Effacer) => "Effacer".into(),
                    Touche::Large(Large::Entree) => "Entrée".into(),
                };
                let k = if matches!(t, Touche::Car(_)) {
                    (s * 1.5).floor().max(1.0)
                } else {
                    s
                };
                // (Un nom trop large pour sa touche : plus petit.)
                let large = Ui::text_width(&nom, k);
                let k = if large > w - 4.0 {
                    (k * (w - 4.0) / large).floor().max(1.0)
                } else {
                    k
                };
                let tw = Ui::text_width(&nom, k);
                let couleur = if choisie {
                    [0.05, 0.05, 0.05, 1.0]
                } else {
                    [1.0, 1.0, 1.0, 1.0]
                };
                ui.text(x + (w - tw) / 2.0, y + (h - 8.0 * k) / 2.0, k, couleur, nom);
            }
        }
    }
}

/// La touche de la rangée `rang` (0 à 3 : des caractères ; 4 : les touches larges) à la colonne
/// `col`.
fn touche(rang: usize, col: usize, symboles: bool) -> Touche {
    if rang >= 4 {
        return Touche::Large(BAS[large_sous(col)].0);
    }
    let rangees = if symboles { &SYMBOLES } else { &LETTRES };
    let c = rangees[rang]
        .chars()
        .nth(col.min(COLONNES - 1))
        .unwrap_or(' ');
    Touche::Car(c)
}

/// La touche large de la rangée du bas qui couvre la colonne `col`.
fn large_sous(col: usize) -> usize {
    BAS.iter()
        .position(|&(_, c, w)| col >= c && col < c + w)
        .unwrap_or(BAS.len() - 1)
}

/// Une lettre en majuscule (les accents gardés : é → É) ; les autres caractères tels quels.
fn majuscule(c: char) -> char {
    let mut m = c.to_uppercase();
    match (m.next(), m.next()) {
        (Some(u), None) if (u as u32) < 256 => u,
        _ => c,
    }
}

/// La place du clavier à l'écran : en bas au milieu, cinq rangées de onze touches sous deux
/// lignes d'aide.
struct Disposition {
    s: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    /// L'air sous le clavier.
    marge: f32,
    touche: f32,
    ecart: f32,
}

impl Disposition {
    fn new(size: (f32, f32)) -> Disposition {
        let s = crate::menu::echelle_jeu(size.1);
        let ecart = 2.0 * s;
        // Onze touches dans la largeur (au plus 30 unités chacune), cinq rangées dans 45 % de
        // la hauteur.
        let entete = (6.0 + 10.0 * AIDE_LIGNES as f32) * s;
        let touche = (30.0 * s)
            .min((size.0 - 16.0 * s) / COLONNES as f32 - ecart)
            .min((size.1 * 0.45 - entete - 2.0 * s) / 5.0 - ecart)
            .max(10.0);
        let w = COLONNES as f32 * (touche + ecart) - ecart + 8.0 * s;
        let h = entete + 5.0 * (touche + ecart);
        let marge = 6.0 * s;
        Disposition {
            s,
            x: (size.0 - w) / 2.0,
            y: size.1 - h - marge,
            w,
            h,
            marge,
            touche,
            ecart,
        }
    }

    /// Le rectangle de la touche de la rangée `rang`, colonne `col`, large de `larg` colonnes.
    fn case(&self, rang: usize, col: usize, larg: usize) -> [f32; 4] {
        let pas = self.touche + self.ecart;
        [
            self.x + 4.0 * self.s + col as f32 * pas,
            self.y + (6.0 + 10.0 * AIDE_LIGNES as f32) * self.s + rang as f32 * pas,
            larg as f32 * pas - self.ecart,
            self.touche,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minelib_platform::Pad;

    fn avec(pad: &Pad) -> Input {
        let mut i = Input::default();
        i.pad = Some(pad.clone());
        i
    }

    /// Ouvert quand un champ veut le clavier et qu'on joue à la manette ; A écrit la touche
    /// choisie, la croix en choisit une autre, LT met les majuscules, X efface, Menu valide, B
    /// le ferme jusqu'au prochain clic sur un champ.
    #[test]
    fn la_manette_ecrit_avec_le_clavier_a_l_ecran() {
        let mut k = ClavierManette::default();
        let mut pad = Pad::default();
        // Sans champ, ou sans manette : rien.
        assert!(k.image(&avec(&pad), false, false, true, 0.016).is_none());
        assert!(k.image(&avec(&pad), true, false, false, 0.016).is_none());
        // Il s'ouvre (les boutons déjà enfoncés n'y font rien).
        pad.set(B::A, true);
        let i = k.image(&avec(&pad), true, false, true, 0.016).unwrap();
        assert!(k.ouvert() && i.text.is_empty());
        pad.end_frame();
        pad.set(B::A, false);
        // La croix : une rangée plus bas (« a »), A l'écrit.
        let presse = |k: &mut ClavierManette, pad: &mut Pad, b: B| {
            pad.set(b, true);
            let i = k.image(&avec(pad), true, false, true, 0.016).unwrap();
            pad.end_frame();
            pad.set(b, false);
            k.image(&avec(pad), true, false, true, 0.016);
            i
        };
        presse(&mut k, &mut pad, B::Bas);
        assert_eq!(presse(&mut k, &mut pad, B::A).text, "a");
        // Majuscules : « Z » ; le « é » du bout de la rangée devient « É ».
        presse(&mut k, &mut pad, B::LT);
        presse(&mut k, &mut pad, B::Droite);
        assert_eq!(presse(&mut k, &mut pad, B::A).text, "Z");
        for _ in 0..20 {
            presse(&mut k, &mut pad, B::Droite);
        }
        assert_eq!(presse(&mut k, &mut pad, B::A).text, "É");
        // X efface, Menu valide (Retour arrière, Entrée).
        assert!(presse(&mut k, &mut pad, B::X).pressed(KeyCode::Backspace));
        assert!(presse(&mut k, &mut pad, B::Menu).pressed(KeyCode::Enter));
        // La rangée du bas : « Espace » écrit une espace.
        for _ in 0..4 {
            presse(&mut k, &mut pad, B::Bas);
        }
        for _ in 0..20 {
            presse(&mut k, &mut pad, B::Gauche);
        }
        presse(&mut k, &mut pad, B::Droite);
        presse(&mut k, &mut pad, B::Droite);
        assert_eq!(k.touche(), Touche::Large(Large::Espace));
        assert_eq!(presse(&mut k, &mut pad, B::A).text, " ");
        // B le ferme : le champ veut toujours le clavier, mais il reste fermé...
        presse(&mut k, &mut pad, B::B);
        assert!(!k.ouvert());
        assert!(k.image(&avec(&pad), true, false, true, 0.016).is_none());
        // ... jusqu'à un clic sur un champ.
        assert!(k.image(&avec(&pad), true, true, true, 0.016).is_some());
        assert!(k.ouvert());
    }

    /// Toutes les touches sont des caractères que la police du jeu dessine (Latin-1), onze par
    /// rangée, et le clavier tient dans l'écran.
    #[test]
    fn le_clavier_tient_et_s_ecrit() {
        for r in LETTRES.iter().chain(SYMBOLES.iter()) {
            assert_eq!(r.chars().count(), COLONNES, "{r}");
            assert!(r.chars().all(|c| (c as u32) < 256), "{r}");
        }
        assert_eq!(BAS.iter().map(|b| b.2).sum::<usize>(), COLONNES);
        for size in [(1280.0, 720.0), (1920.0, 1080.0), (800.0, 600.0)] {
            let d = Disposition::new(size);
            assert!(d.x >= 0.0 && d.x + d.w <= size.0 && d.y >= 0.0, "{size:?}");
            let [x, _, w, _] = d.case(4, 9, 2);
            assert!(x + w <= d.x + d.w);
        }
        assert_eq!(majuscule('ç'), 'Ç');
        assert_eq!(majuscule('µ'), 'µ');
    }
}
