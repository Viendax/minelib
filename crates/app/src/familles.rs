//! (v505) Les familles du FPS en ligne : on joue avec ceux qui visent comme soi.
//!
//! Viendax, 12 décembre : « peu importe le device, joueurs manette avec joueurs manette,
//! clavier-souris avec clavier-souris en multi FPS ; si on change en cours de partie, fais ce
//! qu'il faut pour que les joueurs n'aient pas du tout envie de le faire, mais que si c'est de
//! temps en temps, loin dans le temps, ça va » (13 h 11) ; « détecte aussi les mouvements
//! impossibles, genre s'il dit au jeu j'ai une manette alors qu'il est à la souris » (13 h 14) ;
//! « pareil, détecter si sur mobile on fait genre on joue tactile alors qu'on joue manette :
//! chaque cas » (13 h 40).
//!
//! Trois familles, de la moins forte à la plus forte pour viser : tactile, manette,
//! clavier-souris (`proto::FAMILLE_*`). L'appareil ne compte pas : une manette sur téléphone
//! joue avec les manettes des PC.
//!
//! Ce module tient, dans le jeu :
//! - **la famille qui cherche** (`Familles::recherche`) : celle de l'appareil dont on s'est servi
//!   en dernier dans le jeu (pas dans les menus : beaucoup jouent à la manette et cliquent les
//!   menus à la souris), ou celle de la façon de jouer choisie dans les réglages ; le relais met
//!   ensemble ceux de la même famille (un groupe d'amis : la plus forte des leurs) et dit au jeu
//!   la famille de sa partie (`Response::RoomFamily`) ;
//! - **en partie** (`Familles::image`) : un appareil plus fort que la partie (la souris dans une
//!   partie de manettes) ne commande rien avant la manche suivante. S'il a servi en dernier, il
//!   commande dès la manche suivante, et c'est un changement compté. Un appareil moins fort ou de
//!   la même famille commande tout de suite, sans rien compter (une manette dans une partie de
//!   clavier-souris ne gêne personne) ;
//! - **les changements comptés** (`Familles::compter`) : de temps en temps, rien ; un deuxième
//!   en trois jours, le jeu prévient ; un troisième, il cherche avec les clavier-souris pendant un
//!   jour (le relais compte aussi ceux que voit le garant vérificateur : un jeu qui ne dirait rien
//!   n'y échappe pas) ;
//! - **la forme des gestes** (`Gestes`) : des doigts qui se posent toujours au même point (une
//!   appli qui fait passer une manette pour des doigts), un stick qui ne vaut jamais que 0 ou 1
//!   (un clavier qui passe pour une manette). Le jeu compte alors l'appareil dans sa vraie famille.
//!
//! Ce que le jeu déclare à chaque pas (`NetInput::famille`) sert au garant vérificateur : il
//! contrôle les mouvements impossibles pour cette famille (`anticheat::FamilyTracker`) et dit au
//! relais un changement vers une famille plus forte que la partie.

use std::collections::VecDeque;

use crate::keys::{Action, Bind, Bindings};
use minelib_assets::PlayStyle;
use minelib_net::proto::{famille_force, FAMILLE_CLAVIER, FAMILLE_MANETTE, FAMILLE_TACTILE};
use minelib_platform::{FingerPhase, Input};

/// Fenêtre où les changements se comptent (secondes) : trois jours.
pub const FENETRE_S: u64 = 3 * 86_400;
/// Au troisième changement dans la fenêtre : on cherche avec les clavier-souris pendant…
pub const PENALITE_S: u64 = 86_400;
/// La souris ne compte que si elle a bougé d'au moins tant de points en `SOURIS_OUBLI_S` (un
/// bureau cogné la fait bouger de quelques points).
const SOURIS_POINTS: f32 = 12.0;
const SOURIS_OUBLI_S: f32 = 0.3;

/// Le nom d'une famille.
pub fn nom(f: u8) -> &'static str {
    match f {
        FAMILLE_MANETTE => "manette",
        FAMILLE_TACTILE => "tactile",
        _ => "clavier-souris",
    }
}

/// « avec les manettes », « avec les joueurs au doigt », « avec les clavier-souris ».
pub fn avec(f: u8) -> &'static str {
    match f {
        FAMILLE_MANETTE => "avec les manettes",
        FAMILLE_TACTILE => "avec les joueurs au doigt",
        _ => "avec les clavier-souris",
    }
}

/// L'appareil d'une famille, dans une phrase : « la manette », « les doigts »…
fn appareil_de(f: u8) -> &'static str {
    match f {
        FAMILLE_MANETTE => "la manette",
        FAMILLE_TACTILE => "les doigts",
        _ => "le clavier et la souris",
    }
}

/// L'heure (secondes unix).
pub fn maintenant() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Le temps qui reste jusqu'à `jusqu_a` : « 6 jours », « 23 h », « 12 min ».
pub fn reste(jusqu_a: u64, now: u64) -> String {
    let s = jusqu_a.saturating_sub(now);
    if s >= 2 * 86_400 {
        format!("{} jours", s.div_ceil(86_400))
    } else if s >= 2 * 3600 {
        format!("{} h", s.div_ceil(3600))
    } else {
        format!("{} min", s.div_ceil(60).max(1))
    }
}

/// Les actions du FPS qui font jouer (se déplacer, viser, tirer, changer d'arme) : leurs
/// touches ne commandent pas dans une partie d'une famille moins forte que le clavier (les
/// autres, si : tchat, micro, scores, votes, achats…).
const CONTROLES: [Action; 25] = [
    Action::FpsForward,
    Action::FpsBack,
    Action::FpsLeft,
    Action::FpsRight,
    Action::FpsJump,
    Action::FpsDuck,
    Action::FpsWalk,
    Action::FpsFire,
    Action::FpsScope,
    Action::FpsReload,
    Action::FpsUse,
    Action::FpsDrop,
    Action::FpsPrimary,
    Action::FpsSecondary,
    Action::FpsKnife,
    Action::FpsGrenade,
    Action::FpsBomb,
    Action::FpsLastWeapon,
    Action::FpsNextWeapon,
    Action::FpsPrevWeapon,
    Action::FpsHe,
    Action::FpsFlash,
    Action::FpsSmoke,
    Action::FpsDecoy,
    Action::FpsMolotov,
];

/// Cette touche fait-elle jouer en FPS (`CONTROLES`) ?
pub fn controle(keys: &Bindings, k: minelib_platform::KeyCode) -> bool {
    CONTROLES.iter().any(|a| keys.get(*a) == Some(Bind::Key(k)))
}

/// La famille d'une façon de jouer fixée (`None` : automatique).
pub fn de_facon(p: PlayStyle) -> Option<u8> {
    match p {
        PlayStyle::Keyboard => Some(FAMILLE_CLAVIER),
        PlayStyle::Pad => Some(FAMILLE_MANETTE),
        PlayStyle::Touch => Some(FAMILLE_TACTILE),
        PlayStyle::Auto => None,
    }
}

/// La plus forte de deux familles.
fn forte(a: u8, b: u8) -> u8 {
    if famille_force(a) >= famille_force(b) {
        a
    } else {
        b
    }
}

/// Ce qui a commandé le jeu à cette image (pas les menus) : une touche qui fait jouer (`controle`
/// la reconnaît : pas Échap, ni le tchat, ni le micro…), un bouton ou un vrai mouvement de la
/// souris ; un bouton, un stick ou une gâchette de la manette ; un doigt qui se pose.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Usage {
    pub clavier: bool,
    pub manette: bool,
    pub doigts: bool,
}

/// Ce que l'image fait du clavier et de la souris, et la façon de jouer qui vaut pour elle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Filtre {
    pub facon: PlayStyle,
    /// Le clavier et la souris ne commandent pas le jeu (`sans_clavier`) : seules restent les
    /// touches qui ne font pas jouer (Échap, touches de fonction, tchat, micro, scores…).
    pub sans_clavier: bool,
}

/// Les familles, vues de ce jeu.
pub struct Familles {
    /// Famille de l'appareil dont on s'est servi en dernier dans le jeu.
    appareil: u8,
    /// La partie en ligne en cours : son numéro et sa famille (dite par le relais).
    partie: Option<(u64, u8)>,
    /// La plus forte famille qui commande cette manche : celle de la partie, ou plus forte
    /// après un changement compté.
    permise: u8,
    /// La famille de l'appareil qui commande (celle qui est déclarée à chaque pas).
    joue: u8,
    /// Un appareil plus fort que `permise` a servi en dernier pendant cette manche.
    veut: Option<u8>,
    /// Le message de cette manche est montré.
    prevenu: bool,
    /// Mouvement récent de la souris (points, s'efface en `SOURIS_OUBLI_S`).
    souris: f32,
    /// Changements comptés (secondes unix, dans la fenêtre) ; jusqu'à quand on cherche avec les
    /// clavier-souris (secondes unix ; 0 : non).
    pub changements: Vec<u64>,
    pub clavier_jusqu_a: u64,
    /// La forme des gestes.
    pub gestes: Gestes,
    /// Messages à montrer (pris par `messages`).
    a_dire: Vec<String>,
    /// Quelque chose à enregistrer (changements, pénalité).
    pub a_ecrire: bool,
}

impl Familles {
    /// `depart` : la famille de l'appareil le plus probable avant tout geste (une manette
    /// branchée : la manette ; un téléphone : les doigts ; sinon le clavier et la souris).
    pub fn new(depart: u8) -> Self {
        Self {
            appareil: depart,
            partie: None,
            permise: FAMILLE_CLAVIER,
            joue: depart,
            veut: None,
            prevenu: false,
            souris: 0.0,
            changements: Vec::new(),
            clavier_jusqu_a: 0,
            gestes: Gestes::default(),
            a_dire: Vec::new(),
            a_ecrire: false,
        }
    }

    /// La famille avec laquelle on cherche une partie : la façon de jouer choisie, sinon
    /// l'appareil ; avec les clavier-souris pendant une pénalité.
    pub fn recherche(&self, reglage: PlayStyle, now: u64) -> u8 {
        if self.clavier_jusqu_a > now {
            return FAMILLE_CLAVIER;
        }
        de_facon(reglage).map_or(self.appareil, |f| self.vraie(f))
    }

    /// La famille déclarée à chaque pas (`NetInput::famille`).
    pub fn declaree(&self) -> u8 {
        if self.partie.is_some() {
            self.joue
        } else {
            self.appareil
        }
    }

    /// On entre dans une partie en ligne (son numéro, sa famille : `Some`), ou on en sort
    /// (`None`).
    pub fn entre(&mut self, partie: Option<(u64, u8)>) {
        if self.partie == partie {
            return;
        }
        self.partie = partie;
        self.permise = partie.map_or(FAMILLE_CLAVIER, |p| p.1);
        self.veut = None;
        self.prevenu = false;
        self.joue = if famille_force(self.appareil) <= famille_force(self.permise) {
            self.appareil
        } else {
            self.permise
        };
    }

    /// La famille réelle d'un appareil, d'après la forme de ses gestes.
    fn vraie(&self, f: u8) -> u8 {
        match f {
            FAMILLE_TACTILE if self.gestes.doigts_faux => FAMILLE_MANETTE,
            FAMILLE_MANETTE if self.gestes.manette_clavier => FAMILLE_CLAVIER,
            f => f,
        }
    }

    /// Cette famille commande-t-elle cette manche ?
    fn permis(&self, f: u8) -> bool {
        famille_force(f) <= famille_force(self.permise)
    }

    /// Ce qui a commandé le jeu à cette image, dans les entrées brutes (avant les doigts et la
    /// manette). `controle` : cette touche fait-elle jouer (se déplacer, viser, tirer, changer
    /// d'arme) ? `dt` : la durée de l'image.
    pub fn usage(
        &mut self,
        input: &Input,
        controle: impl Fn(minelib_platform::KeyCode) -> bool,
        dt: f32,
    ) -> Usage {
        let d = input.mouse_delta;
        self.souris =
            self.souris * (-dt.max(0.0) / SOURIS_OUBLI_S).exp() + (d.0.abs() + d.1.abs()) as f32;
        let clavier = input.pressed_keys().into_iter().any(&controle)
            || input.any_mouse_pressed()
            || input.scroll != 0.0
            || self.souris >= SOURIS_POINTS;
        let manette = input.pad.as_ref().is_some_and(minelib_platform::Pad::used);
        let doigts = input
            .fingers
            .iter()
            .any(|f| matches!(f.phase, FingerPhase::Down));
        Usage {
            clavier,
            manette,
            doigts,
        }
    }

    /// Une image : ce qui a commandé le jeu (`u`), la façon de jouer des réglages, une interface
    /// ouverte (menu, tchat, inventaire : tout y marche avec tout). Rend ce que la session doit
    /// faire de l'image.
    pub fn image(&mut self, u: Usage, reglage: PlayStyle, interface: bool) -> Filtre {
        // Les familles des appareils qui ont servi, selon la façon de jouer : une façon fixée ne
        // laisse commander que son appareil (les autres ne font rien dans le jeu).
        let fixe = de_facon(reglage);
        let mut servis: Vec<u8> = Vec::new();
        for (sert, f) in [
            (u.doigts, FAMILLE_TACTILE),
            (u.manette, FAMILLE_MANETTE),
            (u.clavier, FAMILLE_CLAVIER),
        ] {
            if sert && !interface && fixe.is_none_or(|x| x == f) {
                servis.push(self.vraie(f));
            }
        }
        // Hors partie : l'appareil qui cherchera.
        if let Some(&f) = servis.iter().max_by_key(|f| famille_force(**f)) {
            if self.partie.is_none() {
                self.appareil = f;
                self.joue = f;
            }
        }
        if self.partie.is_none() || interface {
            return Filtre {
                facon: reglage,
                sans_clavier: false,
            };
        }
        // En partie : ce qui est plus fort que la manche ne commande pas avant la suivante.
        let bloques: Vec<u8> = servis
            .iter()
            .copied()
            .filter(|f| !self.permis(*f))
            .collect();
        let permis: Vec<u8> = servis.iter().copied().filter(|f| self.permis(*f)).collect();
        if let Some(&f) = bloques.iter().max_by_key(|f| famille_force(**f)) {
            self.veut = Some(self.veut.map_or(f, |v| forte(v, f)));
            if !self.prevenu {
                self.prevenu = true;
                let partie = self.partie.map_or(FAMILLE_CLAVIER, |p| p.1);
                self.a_dire.push(format!(
                    "Cette partie se joue {} : {} commandera à la manche suivante.",
                    avec(partie),
                    appareil_de(f)
                ));
            }
        } else if let Some(&f) = permis.iter().max_by_key(|f| famille_force(**f)) {
            // Il est revenu à un appareil permis : rien ne changera à la manche suivante.
            self.veut = None;
            self.joue = f;
            self.appareil = f;
        }
        // La façon de jouer de l'image : celle des réglages si elle est permise, sinon celle de
        // l'appareil permis le plus fort.
        let clavier_ok = self.permis(FAMILLE_CLAVIER);
        let manette_ok = self.permis(self.vraie(FAMILLE_MANETTE));
        let doigts_ok = self.permis(self.vraie(FAMILLE_TACTILE));
        let ok = |f: u8| match f {
            FAMILLE_CLAVIER => clavier_ok,
            FAMILLE_MANETTE => manette_ok,
            _ => doigts_ok,
        };
        let facon_image = match fixe {
            Some(f) if ok(f) => reglage,
            None if clavier_ok => PlayStyle::Auto,
            None if manette_ok && doigts_ok => PlayStyle::Auto,
            _ if manette_ok => PlayStyle::Pad,
            _ if doigts_ok => PlayStyle::Touch,
            // Rien n'est permis (des doigts qui n'en sont pas, dans une partie au doigt) : seul
            // Échap marche, jusqu'à la manche suivante.
            _ => PlayStyle::Keyboard,
        };
        Filtre {
            facon: facon_image,
            sans_clavier: !clavier_ok,
        }
    }

    /// Une nouvelle manche commence : l'appareil plus fort qui a servi en dernier commande
    /// maintenant, et c'est un changement compté (`now` : secondes unix).
    pub fn nouvelle_manche(&mut self, now: u64) {
        self.prevenu = false;
        if let Some(v) = self.veut.take() {
            if !self.permis(v) {
                self.permise = v;
                self.joue = v;
                self.appareil = v;
                self.compter(now);
            }
        }
    }

    /// Un changement vers une famille plus forte que la partie : de temps en temps, rien ; un
    /// deuxième en trois jours, le jeu prévient ; un troisième, on cherche avec les
    /// clavier-souris pendant un jour.
    pub fn compter(&mut self, now: u64) {
        self.changements
            .retain(|&t| now.saturating_sub(t) < FENETRE_S && t <= now + 60);
        self.changements.push(now);
        self.a_ecrire = true;
        let n = self.changements.len();
        let joue = appareil_de(self.joue);
        let msg = match n {
            1 => format!(
                "Tu joues maintenant avec {joue}. Changer pendant une partie, de temps en temps, \
                 ça va ; souvent, tu joueras avec les clavier-souris pendant un jour."
            ),
            2 => "Deuxième changement en trois jours : au prochain, tu joueras avec les \
                  clavier-souris pendant un jour."
                .to_string(),
            _ => {
                self.clavier_jusqu_a = now + PENALITE_S;
                self.changements.clear();
                "Trois changements en trois jours : pendant un jour, tu joues avec les \
                 clavier-souris."
                    .to_string()
            }
        };
        self.a_dire.push(msg);
    }

    /// Le relais range ce joueur avec les clavier-souris jusqu'à `jusqu_a` (secondes unix).
    pub fn force_clavier(&mut self, jusqu_a: u64) {
        if jusqu_a > self.clavier_jusqu_a {
            self.clavier_jusqu_a = jusqu_a;
            self.a_ecrire = true;
        }
    }

    /// Les messages à montrer depuis la dernière fois.
    pub fn messages(&mut self) -> Vec<String> {
        std::mem::take(&mut self.a_dire)
    }

    /// Ce qui s'enregistre avec le compte (`comptes/<pseudo>.familles`).
    pub fn ecrire(&self) -> String {
        let mut s = String::new();
        if self.clavier_jusqu_a > 0 {
            s.push_str(&format!("clavier_jusqu_a {}\n", self.clavier_jusqu_a));
        }
        for t in &self.changements {
            s.push_str(&format!("changement {t}\n"));
        }
        s
    }

    /// Relit ce que `ecrire` a enregistré.
    pub fn lire(&mut self, texte: &str) {
        self.changements.clear();
        self.clavier_jusqu_a = 0;
        for l in texte.lines() {
            let mut m = l.split_whitespace();
            match (m.next(), m.next().and_then(|v| v.parse::<u64>().ok())) {
                (Some("clavier_jusqu_a"), Some(v)) => self.clavier_jusqu_a = v,
                (Some("changement"), Some(v)) if self.changements.len() < 64 => {
                    self.changements.push(v)
                }
                _ => {}
            }
        }
    }
}

/// Une pose de doigt tombée à moins de tant de pixels d'une pose d'avant compte comme « au même
/// point » ; tant de poses gardées ; il en faut tant au même point, sur au moins tant de poses.
const MEME_POINT_PX: f32 = 0.5;
const POSES_GARDEES: usize = 40;
const POSES_MEMES: u32 = 10;
const POSES_MIN: u32 = 12;
/// Un stick « parti » : passé de moins de `DEPART_BAS` à plus de `DEPART_HAUT` ; une valeur
/// entre-deux est entre `ENTRE_BAS` et `ENTRE_HAUT` sur un axe. Tant de départs sans une seule
/// valeur entre-deux : ce n'est pas un vrai stick.
const DEPART_BAS: f32 = 0.3;
const DEPART_HAUT: f32 = 0.5;
const ENTRE_BAS: f32 = 0.05;
const ENTRE_HAUT: f32 = 0.95;
const DEPARTS_MIN: u32 = 20;

/// La forme des gestes : ce que les appareils font et que leur nom ne dit pas.
///
/// - **Des doigts qui n'en sont pas.** Une appli qui fait passer une manette (ou un clavier) pour
///   des doigts pose son doigt de déplacement, et celui de la vue, toujours au même point : le
///   centre du joystick qu'on lui a réglé. Un pouce ne retombe presque jamais sur le même pixel
///   quand il se pose pour marcher ou viser (seuls les départs des joysticks comptent, pas les
///   boutons, que le pouce vise). Dix poses au même point (à un demi-pixel près) sur les quarante
///   dernières : ce sont des doigts fabriqués, de la famille des manettes. (Même un écran qui ne
///   donne les doigts qu'à quatre pixels près n'y arrive qu'une fois sur dix mille.)
/// - **Un stick qui ne vaut que 0 ou 1.** Un clavier qui passe pour une manette (un logiciel qui
///   en fabrique une) pousse ses sticks d'un coup, à fond. Un vrai stick passe par des valeurs
///   entre-deux en partant (le pouce met plusieurs images à le pousser). Vingt départs sans une
///   valeur entre-deux : c'est un clavier.
#[derive(Default)]
pub struct Gestes {
    /// Les dernières poses, et si chacune est tombée au même point qu'une pose d'avant.
    poses: VecDeque<((f32, f32), bool)>,
    nb_poses: u32,
    departs: u32,
    entre_deux: bool,
    haut: bool,
    /// Ce qui a été trouvé.
    pub doigts_faux: bool,
    pub manette_clavier: bool,
}

impl Gestes {
    /// Un doigt se pose pour un joystick (déplacement ou vue), en `p` (pixels).
    pub fn pose(&mut self, p: (f32, f32)) {
        self.nb_poses += 1;
        let meme = self
            .poses
            .iter()
            .any(|(q, _)| (q.0 - p.0).abs() <= MEME_POINT_PX && (q.1 - p.1).abs() <= MEME_POINT_PX);
        self.poses.push_back((p, meme));
        if self.poses.len() > POSES_GARDEES {
            self.poses.pop_front();
        }
        let memes = self.poses.iter().filter(|(_, m)| *m).count() as u32;
        if self.nb_poses >= POSES_MIN && memes >= POSES_MEMES {
            self.doigts_faux = true;
        }
    }

    /// Le stick gauche de la manette à cette image (valeurs brutes).
    pub fn stick(&mut self, s: (f32, f32)) {
        let l = s.0.abs().max(s.1.abs());
        let entre = |v: f32| (ENTRE_BAS..ENTRE_HAUT).contains(&v.abs());
        if entre(s.0) || entre(s.1) {
            self.entre_deux = true;
        }
        if !self.haut && l > DEPART_HAUT {
            self.haut = true;
            self.departs += 1;
        } else if self.haut && l < DEPART_BAS {
            self.haut = false;
        }
        if self.departs >= DEPARTS_MIN && !self.entre_deux {
            self.manette_clavier = true;
        }
        // Un vrai stick l'a montré : on ne le soupçonne plus.
        if self.entre_deux {
            self.manette_clavier = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(clavier: bool, manette: bool, doigts: bool) -> Usage {
        Usage {
            clavier,
            manette,
            doigts,
        }
    }

    /// Hors partie, la famille qui cherche est celle de l'appareil dont on s'est servi en
    /// dernier dans le jeu (pas dans les menus), ou celle de la façon de jouer choisie.
    #[test]
    fn on_cherche_avec_l_appareil_du_jeu() {
        let mut f = Familles::new(FAMILLE_CLAVIER);
        f.image(u(false, true, false), PlayStyle::Auto, false);
        assert_eq!(f.recherche(PlayStyle::Auto, 0), FAMILLE_MANETTE);
        // La souris dans un menu ne change rien.
        f.image(u(true, false, false), PlayStyle::Auto, true);
        assert_eq!(f.recherche(PlayStyle::Auto, 0), FAMILLE_MANETTE);
        // La façon de jouer fixée décide.
        assert_eq!(f.recherche(PlayStyle::Touch, 0), FAMILLE_TACTILE);
        // Deux appareils dans la même image : le plus fort.
        f.image(u(true, true, false), PlayStyle::Auto, false);
        assert_eq!(f.recherche(PlayStyle::Auto, 0), FAMILLE_CLAVIER);
    }

    /// « Joueurs manette avec joueurs manette » : dans une partie de manettes, la souris ne
    /// commande rien avant la manche suivante ; si elle a servi en dernier, elle commande dès la
    /// manche suivante, et c'est un changement compté.
    #[test]
    fn la_souris_attend_la_manche_suivante() {
        let mut f = Familles::new(FAMILLE_MANETTE);
        f.entre(Some((1, FAMILLE_MANETTE)));
        let a = f.image(u(false, true, false), PlayStyle::Auto, false);
        assert_eq!((a.facon, a.sans_clavier), (PlayStyle::Auto, true));
        assert_eq!(f.declaree(), FAMILLE_MANETTE);
        let b = f.image(u(true, false, false), PlayStyle::Auto, false);
        assert!(b.sans_clavier, "la souris ne commande pas");
        assert_eq!(f.declaree(), FAMILLE_MANETTE);
        let m = f.messages();
        assert_eq!(m.len(), 1);
        assert!(m[0].contains("à la manche suivante"), "{m:?}");
        // Prévenu une fois par manche.
        f.image(u(true, false, false), PlayStyle::Auto, false);
        assert!(f.messages().is_empty());
        f.nouvelle_manche(1000);
        let c = f.image(u(true, false, false), PlayStyle::Auto, false);
        assert!(!c.sans_clavier, "la souris commande à la manche suivante");
        assert_eq!(f.declaree(), FAMILLE_CLAVIER);
        assert_eq!(f.changements, vec![1000]);
    }

    /// Revenu à la manette avant la fin de la manche : rien ne change, rien n'est compté.
    #[test]
    fn revenir_a_la_manette_ne_compte_pas() {
        let mut f = Familles::new(FAMILLE_MANETTE);
        f.entre(Some((1, FAMILLE_MANETTE)));
        f.image(u(true, false, false), PlayStyle::Auto, false);
        f.image(u(false, true, false), PlayStyle::Auto, false);
        f.nouvelle_manche(1000);
        assert!(
            f.image(u(true, false, false), PlayStyle::Auto, false)
                .sans_clavier
        );
        assert!(f.changements.is_empty());
    }

    /// Un appareil moins fort que la partie commande tout de suite, sans rien compter : une
    /// manette dans une partie de clavier-souris, des doigts dans une partie de manettes.
    #[test]
    fn un_appareil_moins_fort_joue_tout_de_suite() {
        let mut f = Familles::new(FAMILLE_CLAVIER);
        f.entre(Some((1, FAMILLE_CLAVIER)));
        let a = f.image(u(false, true, false), PlayStyle::Auto, false);
        assert_eq!((a.facon, a.sans_clavier), (PlayStyle::Auto, false));
        assert_eq!(f.declaree(), FAMILLE_MANETTE);
        let mut g = Familles::new(FAMILLE_MANETTE);
        g.entre(Some((1, FAMILLE_MANETTE)));
        g.image(u(false, false, true), PlayStyle::Auto, false);
        assert_eq!(g.declaree(), FAMILLE_TACTILE);
        g.nouvelle_manche(5);
        assert!(g.changements.is_empty() && g.messages().is_empty());
    }

    /// Dans une partie au doigt, ni la manette ni le clavier ne commandent : la façon de jouer de
    /// l'image est « Tactile ».
    #[test]
    fn une_partie_au_doigt() {
        let mut f = Familles::new(FAMILLE_TACTILE);
        f.entre(Some((1, FAMILLE_TACTILE)));
        let a = f.image(u(false, true, false), PlayStyle::Auto, false);
        assert_eq!((a.facon, a.sans_clavier), (PlayStyle::Touch, true));
        assert!(f.messages()[0].contains("au doigt"));
        // Une façon de jouer fixée plus forte : c'est l'appareil permis qui commande.
        let b = f.image(u(false, false, true), PlayStyle::Pad, false);
        assert_eq!(b.facon, PlayStyle::Touch);
    }

    /// « De temps en temps, ça va » ; souvent, avec les clavier-souris pendant un jour, et le jeu
    /// prévient avant.
    #[test]
    fn trois_changements_en_trois_jours() {
        let mut f = Familles::new(FAMILLE_MANETTE);
        let jour = 86_400;
        f.compter(0);
        assert!(f.messages()[0].contains("de temps en temps"));
        // Un deuxième quatre jours plus tard : le premier est oublié.
        f.compter(4 * jour);
        assert_eq!(f.changements.len(), 1);
        f.compter(5 * jour);
        assert!(f.messages().iter().any(|m| m.contains("au prochain")));
        assert_eq!(f.recherche(PlayStyle::Auto, 5 * jour), FAMILLE_MANETTE);
        f.compter(5 * jour + 10);
        assert_eq!(f.recherche(PlayStyle::Auto, 5 * jour + 20), FAMILLE_CLAVIER);
        assert_eq!(f.recherche(PlayStyle::Pad, 5 * jour + 20), FAMILLE_CLAVIER);
        assert_eq!(f.recherche(PlayStyle::Auto, 6 * jour + 11), FAMILLE_MANETTE);
        // Enregistré avec le compte, relu pareil.
        let mut g = Familles::new(FAMILLE_CLAVIER);
        f.compter(7 * jour);
        g.lire(&f.ecrire());
        assert_eq!(
            (g.clavier_jusqu_a, g.changements.clone()),
            (f.clavier_jusqu_a, f.changements.clone())
        );
    }

    /// « Sur mobile, on joue tactile alors qu'on joue manette » : des doigts qui se posent
    /// toujours au même point sont des doigts fabriqués, de la famille des manettes.
    #[test]
    fn des_doigts_toujours_au_meme_point() {
        let mut g = Gestes::default();
        // De vrais pouces : jamais deux fois au même pixel.
        for i in 0..60 {
            let t = i as f32;
            g.pose((300.0 + (t * 37.0) % 90.0, 700.0 + (t * 53.0) % 70.0));
        }
        assert!(!g.doigts_faux);
        let mut f = Familles::new(FAMILLE_TACTILE);
        for i in 0..20 {
            f.gestes.pose(if i % 2 == 0 {
                (250.0, 800.0)
            } else {
                (1800.0, 500.0)
            });
        }
        assert!(f.gestes.doigts_faux);
        // Dans une partie au doigt, ces doigts-là sont plus forts que la partie.
        f.entre(Some((1, FAMILLE_TACTILE)));
        let a = f.image(u(false, false, true), PlayStyle::Auto, false);
        assert_eq!(
            a.facon,
            PlayStyle::Keyboard,
            "seul Échap marche jusqu'à la manche suivante"
        );
        assert_eq!(f.recherche(PlayStyle::Touch, 0), FAMILLE_MANETTE);
    }

    /// « Un clavier déclaré manette » : un stick qui ne vaut jamais que 0 ou 1.
    #[test]
    fn un_stick_qui_ne_vaut_que_zero_ou_un() {
        let mut g = Gestes::default();
        for _ in 0..25 {
            for _ in 0..5 {
                g.stick((0.0, -1.0));
            }
            for _ in 0..5 {
                g.stick((0.0, 0.0));
            }
        }
        assert!(g.manette_clavier);
        // Un vrai stick passe par des valeurs entre-deux en partant.
        let mut h = Gestes::default();
        for _ in 0..25 {
            for v in [0.2, 0.6, 1.0, 1.0, 1.0] {
                h.stick((0.0, -v));
            }
            for _ in 0..5 {
                h.stick((0.0, 0.0));
            }
        }
        assert!(!h.manette_clavier);
        let mut f = Familles::new(FAMILLE_MANETTE);
        f.gestes = g;
        assert_eq!(f.recherche(PlayStyle::Pad, 0), FAMILLE_CLAVIER);
    }
}
