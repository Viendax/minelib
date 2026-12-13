//! (v499) La manette en jeu et dans les menus, telle que Viendax l'a demandée le 12 décembre :
//! « la compatibilité manette et tactile doit être la même et être dispo aussi sur PC » ;
//! « pense bien le gameplay sur manette comme je l'ai bien pensé avec toi sur PC et mobile » ;
//! « les appareils mobiles ne doivent pas être laissés pour compte sur une option du jeu ou sur
//! manette ».
//!
//! La plateforme donne la manette telle quelle (`Input::pad`) ; ce module en fait ce que le jeu
//! lit déjà, comme `tactile` pour les doigts : des actions tenues ou pressées (`keys::Action`),
//! la rotation de la vue, la molette de la barre d'objets, Échap et Tab. Rien d'autre ne change
//! dans le jeu.
//!
//! Les boutons sont nommés comme sur une Xbox. En construction, comme les jeux de blocs sur
//! console : gâchette droite casse, gauche pose, RB et LB changent de case, Y ouvre
//! l'inventaire, A saute (deux fois : voler), le stick droit enfoncé accroupit, le gauche fait
//! courir. En FPS, comme les jeux de tir sur console : gâchette droite tire, gauche vise, A
//! saute, B s'accroupit, X recharge (tenu : utiliser), Y la dernière arme, RB l'arme suivante,
//! LB les grenades. Ce qui sert rarement est dans un menu (croix bas en construction, croix
//! droite tenue en FPS), comme le menu « … » des commandes tactiles.
//!
//! Dans les menus et les interfaces : le stick gauche déplace un curseur, A clique, X fait le
//! clic droit, B revient (Échap), le stick droit fait défiler.

use crate::keys::{Action, Bind, Bindings};
use minelib_assets::PlayStyle;
use minelib_platform::{Input, KeyCode, Mouse, Pad, PadButton as B, PadKind};
use minelib_render::Ui;

/// En deçà de cette part de sa course, un stick ne commande rien (il ne revient jamais tout à
/// fait au milieu).
const MORT: f32 = 0.18;
/// Un côté du stick gauche poussé de plus de tant tient sa touche (huit directions, comme le
/// joystick tactile).
const POUSSE: f32 = 0.38;
/// FPS : le stick gauche poussé de moins que tant : on marche (sans bruit).
const MARCHE_LENTE: f32 = 0.6;
/// La vue, stick droit à fond : degrés par seconde, de côté et de haut en bas.
const VUE_DEG_S: (f32, f32) = (300.0, 190.0);
/// FPS : X tenu plus de tant de secondes : utiliser ; relâché avant : recharger.
const X_TENU_S: f32 = 0.25;
/// FPS : la croix droite tenue plus de tant de secondes : le menu ; relâchée avant : le tchat.
const DROITE_TENUE_S: f32 = 0.3;
/// Le curseur des menus, stick à fond : part de la hauteur de la fenêtre par seconde.
const CURSEUR_S: f32 = 1.15;
/// La molette des menus, stick droit à fond : crans par seconde.
const MOLETTE_S: f32 = 9.0;

/// Ce que le jeu dit à la manette à chaque image.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cadre {
    /// Mode FPS (sinon : construction).
    pub fps: bool,
    /// Le joueur vole (le stick droit enfoncé descend).
    pub vol: bool,
    /// FPS : un vote attend notre voix (croix haut : oui, croix bas : non).
    pub vote: bool,
}

/// Ce que la manette demande pour cette image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sortie {
    pub tenues: Vec<Action>,
    pub pressees: Vec<Action>,
    /// Rotation de la vue, en degrés : vers la droite, vers le bas (comme la souris).
    pub vue: (f32, f32),
    /// Crans de molette (la barre d'objets : RB la case suivante, LB la précédente).
    pub molette: f32,
    /// Échap (le bouton Menu), Tab tenu (le bouton Vue : la liste des joueurs, les scores).
    pub echap: bool,
    pub tab: bool,
}

/// Une ligne du menu des actions rares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ligne {
    Une(Action),
    Zoom,
    Joueurs,
}

/// La manette d'une partie.
#[derive(Default)]
pub struct Manette {
    /// Construction : accroupi, course (bascules).
    accroupi: bool,
    course: bool,
    /// Le zoom mis, la liste des joueurs montrée (bascules du menu).
    zoom: bool,
    joueurs: bool,
    /// FPS : depuis combien de temps X est tenu, et s'il a déjà fait « utiliser ».
    x_depuis: Option<(f32, bool)>,
    /// FPS : depuis combien de temps la croix droite est tenue.
    droite_depuis: Option<f32>,
    /// Le menu des actions rares est ouvert : la ligne choisie.
    menu: Option<usize>,
    /// Le curseur des menus (pixels) ; `None` : pas encore placé.
    curseur: Option<(f32, f32)>,
    /// La molette des menus, entre deux crans.
    reste_molette: f32,
    /// On se sert de la manette (le curseur des menus se dessine, les aides la nomment).
    vu: bool,
    /// On sort d'un menu, des boutons encore enfoncés (A sur « Reprendre », B pour revenir) :
    /// ils ne font rien dans le jeu tant qu'ils ne sont pas tous relâchés.
    attend: bool,
    /// Dans les menus : où le curseur était quand A (le clic gauche), puis X (le clic droit),
    /// se sont enfoncés. La règle des boutons du jeu (`claude/regles-des-boutons.md`) : un
    /// bouton n'agit qu'au relâcher, appuyé et relâché sur lui ; l'appui est gardé ici d'une
    /// image à l'autre.
    appui: [Option<(f32, f32)>; 2],
}

/// La façon de jouer qui vaut à cette image : celle des réglages (`Options::play_style`). « Manette »
/// sans manette branchée : automatique en attendant (on ne reste jamais sans commandes).
pub fn facon(style: PlayStyle, manette_branchee: bool) -> PlayStyle {
    if style == PlayStyle::Pad && !manette_branchee {
        PlayStyle::Auto
    } else {
        style
    }
}

/// L'appareil dont les réglages des commandes montrent la page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Onglet {
    #[default]
    Clavier,
    Manette,
    Tactile,
}

impl Onglet {
    pub const ALL: [Onglet; 3] = [Onglet::Clavier, Onglet::Manette, Onglet::Tactile];

    pub fn label(self) -> &'static str {
        match self {
            Onglet::Clavier => "Clavier-souris",
            Onglet::Manette => "Manette",
            Onglet::Tactile => "Tactile",
        }
    }

    /// La page d'une façon de jouer fixée (aucune pour « Automatique »).
    pub fn de(style: PlayStyle) -> Option<Onglet> {
        match style {
            PlayStyle::Auto => None,
            PlayStyle::Keyboard => Some(Onglet::Clavier),
            PlayStyle::Pad => Some(Onglet::Manette),
            PlayStyle::Touch => Some(Onglet::Tactile),
        }
    }

    /// La page montrée en ouvrant les réglages : celle de la façon de jouer fixée ; en
    /// automatique, la manette si elle est branchée (« si ma manette est connectée, c'est le
    /// menu manette qui apparaît en premier »), sinon le tactile quand on joue au doigt (un
    /// téléphone), sinon le clavier et la souris.
    pub fn premier(style: PlayStyle, manette_branchee: bool, au_doigt: bool) -> Onglet {
        match Onglet::de(style) {
            Some(o) => o,
            None if manette_branchee => Onglet::Manette,
            None if au_doigt => Onglet::Tactile,
            None => Onglet::Clavier,
        }
    }
}

/// Les touches qui restent au clavier quand une autre façon de jouer est fixée : Échap (le
/// menu, toujours) et les touches de fonction (capture, infos, plein écran de la fenêtre).
pub fn touche_gardee(k: KeyCode) -> bool {
    use KeyCode as K;
    matches!(
        k,
        K::Escape
            | K::F1
            | K::F2
            | K::F3
            | K::F4
            | K::F5
            | K::F6
            | K::F7
            | K::F8
            | K::F9
            | K::F10
            | K::F11
            | K::F12
    )
}

/// Le stick sans sa zone morte : rien près du milieu, puis de 0 à 1 jusqu'au bord, dans la
/// même direction.
pub fn stick(v: (f32, f32)) -> (f32, f32) {
    let l = v.0.hypot(v.1);
    if l <= MORT {
        return (0.0, 0.0);
    }
    let k = ((l - MORT) / (1.0 - MORT)).min(1.0) / l;
    (v.0 * k, v.1 * k)
}

impl Manette {
    /// Se sert-on de la manette ? (Depuis son dernier bouton, jusqu'à la prochaine touche du
    /// clavier, la souris ou un doigt.)
    pub fn vue(&self) -> bool {
        self.vu
    }

    /// Le menu des actions rares est-il ouvert ?
    #[cfg(test)]
    pub fn menu_ouvert(&self) -> bool {
        self.menu.is_some()
    }

    /// Suit qui joue. `Auto` : la manette dès qu'on s'en sert ; plus elle dès qu'une touche, la
    /// souris ou un doigt sert. Façon de jouer fixée : la manette, toujours (« Manette ») ou
    /// jamais (« Clavier-souris », « Tactile »), quoi qu'on touche.
    pub fn suit(&mut self, input: &Input, style: PlayStyle) {
        match facon(style, input.pad.is_some()) {
            PlayStyle::Pad => self.vu = true,
            PlayStyle::Keyboard | PlayStyle::Touch => {
                self.vu = false;
                self.curseur = None;
            }
            PlayStyle::Auto => {
                if input.pad.as_ref().is_some_and(Pad::used) {
                    self.vu = true;
                } else if input.keyboard_or_mouse_used() || !input.fingers.is_empty() {
                    self.vu = false;
                    self.curseur = None;
                }
            }
        }
        if input.pad.is_none() {
            self.vu = false;
        }
    }

    /// Plus rien n'est tenu (un menu s'ouvre, la partie est quittée) ; les bascules
    /// « accroupi » et « course » tombent.
    pub fn lache(&mut self) {
        self.accroupi = false;
        self.course = false;
        self.zoom = false;
        self.joueurs = false;
        self.x_depuis = None;
        self.droite_depuis = None;
        self.menu = None;
        self.attend = true;
    }

    /// La manette de cette image devient ce que le jeu doit faire.
    pub fn jeu(&mut self, pad: &Pad, c: &Cadre, dt: f32) -> Sortie {
        let mut s = Sortie::default();
        // On sort d'un menu : les boutons qui l'ont fermé ne sautent pas, ne lâchent rien.
        if self.attend {
            if pad.any_button() {
                let g = stick(pad.left);
                let (avant, arriere, gauche, droite) = deplacements(c.fps);
                for (a, v) in [(avant, g.1), (arriere, -g.1), (droite, g.0), (gauche, -g.0)] {
                    if v > POUSSE {
                        s.tenues.push(a);
                    }
                }
                s.vue = vue(pad, dt);
                return s;
            }
            self.attend = false;
        }
        // Le menu des actions rares : la croix choisit, A fait, B (ou le bouton qui l'a ouvert)
        // referme. On continue de bouger et de regarder ; les autres boutons attendent.
        let lignes = lignes(c.fps);
        let dans_le_menu = self.menu.is_some();
        if let Some(choix) = self.menu {
            let n = lignes.len();
            if pad.pressed(B::Haut) {
                self.menu = Some((choix + n - 1) % n);
            } else if pad.pressed(B::Bas) {
                self.menu = Some((choix + 1) % n);
            }
            if pad.pressed(B::A) {
                match lignes[choix.min(n - 1)] {
                    Ligne::Une(a) => s.pressees.push(a),
                    Ligne::Zoom => self.zoom = !self.zoom,
                    Ligne::Joueurs => self.joueurs = !self.joueurs,
                }
                self.menu = None;
            } else if pad.pressed(B::B) || pad.pressed(B::Menu) || pad.pressed(B::Droite) {
                self.menu = None;
            }
        }
        // Le stick gauche : les quatre touches de déplacement.
        let g = stick(pad.left);
        let force = g.0.hypot(g.1);
        let (avant, arriere, gauche, droite) = deplacements(c.fps);
        for (a, v) in [(avant, g.1), (arriere, -g.1), (droite, g.0), (gauche, -g.0)] {
            if v > POUSSE {
                s.tenues.push(a);
            }
        }
        // Le stick droit : la vue.
        s.vue = vue(pad, dt);
        s.tab = pad.held(B::Vue) || (self.joueurs && !c.fps);
        if self.zoom && !c.fps {
            s.tenues.push(Action::Zoom);
        }
        if dans_le_menu {
            return s;
        }
        s.echap = pad.pressed(B::Menu);
        let tenu = |s: &mut Sortie, b: B, a: Action| {
            if pad.held(b) {
                s.tenues.push(a);
            }
            if pad.pressed(b) {
                s.pressees.push(a);
            }
        };
        let presse = |s: &mut Sortie, b: B, a: Action| {
            if pad.pressed(b) {
                s.pressees.push(a);
            }
        };
        if c.fps {
            self.accroupi = false;
            self.course = false;
            // Poussé à moitié : on marche sans bruit.
            if force > 0.0 && force < MARCHE_LENTE {
                s.tenues.push(Action::FpsWalk);
            }
            tenu(&mut s, B::RT, Action::FpsFire);
            tenu(&mut s, B::LT, Action::FpsScope);
            tenu(&mut s, B::A, Action::FpsJump);
            tenu(&mut s, B::B, Action::FpsDuck);
            // X : une tape recharge ; tenu, il utilise (ramasser, désamorcer en le gardant).
            match (pad.held(B::X), self.x_depuis) {
                (true, None) => self.x_depuis = Some((0.0, false)),
                (true, Some((t, fait))) => {
                    let t = t + dt;
                    if t >= X_TENU_S {
                        if !fait {
                            s.pressees.push(Action::FpsUse);
                        }
                        s.tenues.push(Action::FpsUse);
                        self.x_depuis = Some((t, true));
                    } else {
                        self.x_depuis = Some((t, fait));
                    }
                }
                (false, Some((_, fait))) => {
                    if !fait {
                        s.pressees.push(Action::FpsReload);
                    }
                    self.x_depuis = None;
                }
                (false, None) => {}
            }
            presse(&mut s, B::Y, Action::FpsLastWeapon);
            presse(&mut s, B::RB, Action::FpsNextWeapon);
            presse(&mut s, B::LB, Action::FpsGrenade);
            if c.vote {
                presse(&mut s, B::Haut, Action::FpsVoteYes);
                presse(&mut s, B::Bas, Action::FpsVoteNo);
            } else {
                // (La bombe tenue se pose : la croix haut gardée enfoncée sur un site.)
                tenu(&mut s, B::Haut, Action::FpsBomb);
                presse(&mut s, B::Bas, Action::FpsKnife);
            }
            presse(&mut s, B::Gauche, Action::FpsBuy);
            // La croix droite : une tape ouvre le tchat ; tenue, le menu des actions rares.
            match (pad.held(B::Droite), self.droite_depuis) {
                (true, None) => self.droite_depuis = Some(0.0),
                (true, Some(t)) => {
                    let t = t + dt;
                    if t >= DROITE_TENUE_S && t - dt < DROITE_TENUE_S {
                        self.menu = Some(0);
                    }
                    self.droite_depuis = Some(t);
                }
                (false, Some(t)) => {
                    if t < DROITE_TENUE_S {
                        s.pressees.push(Action::FpsChat);
                    }
                    self.droite_depuis = None;
                }
                (false, None) => {}
            }
            tenu(&mut s, B::L3, Action::FpsVoice);
            presse(&mut s, B::R3, Action::FpsPing);
        } else {
            self.x_depuis = None;
            self.droite_depuis = None;
            // Le stick gauche enfoncé : courir, tant qu'on avance.
            if pad.pressed(B::L3) {
                self.course = !self.course;
            }
            if force <= 0.0 {
                self.course = false;
            }
            if self.course {
                s.tenues.push(Action::Sprint);
            }
            tenu(&mut s, B::A, Action::Jump);
            // Le stick droit enfoncé : à terre, accroupi puis debout ; en vol, tenu, on descend.
            if c.vol {
                self.accroupi = false;
                tenu(&mut s, B::R3, Action::Sneak);
            } else {
                if pad.pressed(B::R3) {
                    self.accroupi = !self.accroupi;
                    if self.accroupi {
                        s.pressees.push(Action::Sneak);
                    }
                }
                if self.accroupi {
                    s.tenues.push(Action::Sneak);
                }
            }
            tenu(&mut s, B::RT, Action::Attack);
            tenu(&mut s, B::LT, Action::Use);
            presse(&mut s, B::X, Action::Pick);
            presse(&mut s, B::B, Action::Drop);
            presse(&mut s, B::Y, Action::Inventory);
            if pad.pressed(B::RB) {
                s.molette -= 1.0;
            }
            if pad.pressed(B::LB) {
                s.molette += 1.0;
            }
            presse(&mut s, B::Droite, Action::Chat);
            tenu(&mut s, B::Gauche, Action::Talk);
            presse(&mut s, B::Haut, Action::Perspective);
            if pad.pressed(B::Bas) {
                self.menu = Some(0);
            }
        }
        s
    }

    /// Les entrées du jeu pour cette image : celles de `input`, plus ce que demande la manette,
    /// par les touches réglées (les actions sans touche : `Bindings::add_direct`).
    /// `degres_par_point` : ce que vaut un point de souris, en degrés (la vue de la manette
    /// passe par le même chemin que la souris : lunette comprise).
    pub fn entrees(s: &Sortie, input: &Input, keys: &Bindings, degres_par_point: f32) -> Input {
        let mut i = input.clone();
        for a in &s.tenues {
            press(&mut i, keys, *a, false);
        }
        for a in &s.pressees {
            press(&mut i, keys, *a, true);
        }
        if s.echap {
            i.hold(KeyCode::Escape, true);
        }
        if s.tab {
            i.hold(KeyCode::Tab, false);
        }
        let k = degres_par_point.max(1e-6);
        i.mouse_delta.0 += f64::from(s.vue.0 / k);
        i.mouse_delta.1 += f64::from(s.vue.1 / k);
        i.scroll += s.molette;
        i
    }

    /// Dans un menu ou une interface (inventaire, coffre, achat, la télé en plein écran) : le
    /// stick gauche déplace un curseur, A clique, X fait le clic droit, B ou Menu reviennent
    /// (Échap), le stick droit fait défiler. Rend les entrées de l'image avec ce curseur ;
    /// `None` : on ne se sert pas de la manette.
    pub fn interface(&mut self, input: &Input, size: (f32, f32), dt: f32) -> Option<Input> {
        let Some(pad) = input.pad.as_ref().filter(|_| self.vu) else {
            self.appui = [None; 2];
            return None;
        };
        let mut pos = self
            .curseur
            .or(input.cursor)
            .unwrap_or((size.0 / 2.0, size.1 / 2.0));
        let g = stick(pad.left);
        let vitesse = size.1 * CURSEUR_S * dt;
        let courbe = |v: f32| v * v.abs().sqrt();
        pos.0 = (pos.0 + courbe(g.0) * vitesse).clamp(0.0, (size.0 - 1.0).max(0.0));
        pos.1 = (pos.1 - courbe(g.1) * vitesse).clamp(0.0, (size.1 - 1.0).max(0.0));
        self.curseur = Some(pos);
        let mut i = input.clone();
        i.cursor = Some(pos);
        // A : le clic gauche ; X : le droit. Un clic commence quand le bouton s'enfonce (un
        // bouton déjà enfoncé en arrivant dans le menu ne clique rien) et part au relâcher, là
        // où il a commencé (la règle des boutons).
        for (k, (b, m)) in [(B::A, Mouse::Left), (B::X, Mouse::Right)]
            .into_iter()
            .enumerate()
        {
            if pad.pressed(b) {
                self.appui[k] = Some(pos);
                i.hold_mouse(m, true);
            } else if pad.held(b) && self.appui[k].is_some() {
                i.hold_mouse(m, false);
            } else if !pad.held(b) {
                if let Some(debut) = self.appui[k].take() {
                    i.release_mouse(m);
                    i.set_mouse_pressed_at(m, Some(debut));
                    continue;
                }
            }
            if let Some(debut) = self.appui[k] {
                i.set_mouse_pressed_at(m, Some(debut));
            }
        }
        if pad.pressed(B::B) || pad.pressed(B::Menu) {
            i.hold(KeyCode::Escape, true);
        }
        // La molette : par crans entiers (les listes défilent ligne par ligne).
        self.reste_molette += stick(pad.right).1 * MOLETTE_S * dt;
        let crans = self.reste_molette.trunc();
        self.reste_molette -= crans;
        i.scroll += crans;
        Some(i)
    }

    /// Hors des menus : aucun clic de la manette n'y reste commencé (il ne partirait pas plus
    /// tard, au relâcher, dans un autre menu).
    pub fn hors_interface(&mut self) {
        self.appui = [None; 2];
    }

    /// Dessine le curseur des menus, quand on se sert de la manette : un anneau blanc cerclé de
    /// noir, un point au milieu (il ne ressemble pas au viseur du jeu, et se voit sur tout).
    pub fn dessine_curseur(&self, ui: &mut Ui, s: f32) {
        let Some(c) = self.curseur.filter(|_| self.vu) else {
            return;
        };
        let noir = [0.0, 0.0, 0.0, 0.9];
        let blanc = [1.0, 1.0, 1.0, 1.0];
        crate::tactile::anneau(ui, c, 9.5 * s, 4.0 * s, noir);
        crate::tactile::anneau(ui, c, 8.5 * s, 2.0 * s, blanc);
        crate::tactile::disque(ui, c, 3.0 * s, noir);
        crate::tactile::disque(ui, c, 2.0 * s, blanc);
    }

    /// Dessine le menu des actions rares, s'il est ouvert : ses lignes, celle qui est choisie
    /// en clair, et ce que font les boutons (nommés comme sur la manette : `kind`).
    /// (v520) `carte` : les boutons changés de place (les noms suivent).
    pub fn dessine_menu(
        &self,
        ui: &mut Ui,
        size: (f32, f32),
        fps: bool,
        s: f32,
        kind: PadKind,
        carte: &Carte,
    ) {
        let Some(choix) = self.menu else { return };
        let lignes = lignes(fps);
        let aide = format!(
            "Flèches : choisir   {} : faire   {} : fermer",
            carte.bouton(B::A).label(kind),
            carte.bouton(B::B).label(kind)
        );
        let (l, h) = (
            (Ui::text_width(&aide, s) + 12.0 * s).max(150.0 * s),
            14.0 * s,
        );
        let haut = h * lignes.len() as f32 + 16.0 * s;
        let (x, y) = ((size.0 - l) / 2.0, (size.1 - haut) / 2.0);
        ui.rect(
            x - 4.0 * s,
            y - 4.0 * s,
            l + 8.0 * s,
            haut + 8.0 * s,
            [0.0, 0.0, 0.0, 0.7],
        );
        for (i, ligne) in lignes.iter().enumerate() {
            let ly = y + i as f32 * h;
            let actif =
                (*ligne == Ligne::Zoom && self.zoom) || (*ligne == Ligne::Joueurs && self.joueurs);
            if i == choix {
                ui.rect(x, ly, l, h - s, [1.0, 1.0, 1.0, 0.22]);
            }
            if actif {
                ui.rect(x, ly, 2.0 * s, h - s, [0.45, 1.0, 0.5, 0.9]);
            }
            let couleur = if i == choix {
                [1.0, 1.0, 1.0, 1.0]
            } else {
                [0.82, 0.82, 0.82, 1.0]
            };
            ui.text(x + 6.0 * s, ly + 3.0 * s, s, couleur, nom(*ligne));
        }
        ui.text(
            x + 6.0 * s,
            y + haut - 11.0 * s,
            s,
            [0.7, 0.7, 0.7, 1.0],
            &aide,
        );
    }
}

/// Les quatre actions de déplacement du mode : avant, arrière, gauche, droite.
fn deplacements(fps: bool) -> (Action, Action, Action, Action) {
    if fps {
        (
            Action::FpsForward,
            Action::FpsBack,
            Action::FpsLeft,
            Action::FpsRight,
        )
    } else {
        (Action::Forward, Action::Back, Action::Left, Action::Right)
    }
}

/// La rotation de la vue que demande le stick droit pendant `dt` secondes, en degrés (vers la
/// droite, vers le bas). Sa réponse est courbe : poussé un peu, il tourne lentement (viser
/// fin) ; à fond, vite.
fn vue(pad: &Pad, dt: f32) -> (f32, f32) {
    let d = stick(pad.right);
    let courbe = |v: f32| v * v.abs();
    (
        courbe(d.0) * VUE_DEG_S.0 * dt,
        -courbe(d.1) * VUE_DEG_S.1 * dt,
    )
}

/// (v520) Les boutons de la manette changés de place dans les commandes (« changer les
/// boutons » : `Options::pad_map_build`, `pad_map_fps`) : pour chaque bouton sous le doigt,
/// dans l'ordre de `PadButton::ALL`, celui dont il fait le travail. Un échange : aucun travail
/// ne se perd. Seulement en jeu : dans les menus, A clique et B revient, toujours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Carte(pub [u8; 16]);

impl Default for Carte {
    fn default() -> Self {
        Carte(minelib_assets::PAD_MAP_BASE)
    }
}

impl Carte {
    /// Le travail que fait le bouton `b` sous le doigt.
    pub fn travail(&self, b: B) -> B {
        B::ALL[(self.0[b as usize] as usize).min(15)]
    }

    /// Le bouton sous le doigt qui fait le travail `travail` (celui qu'il faut nommer).
    pub fn bouton(&self, travail: B) -> B {
        B::ALL
            .into_iter()
            .find(|b| self.travail(*b) == travail)
            .unwrap_or(travail)
    }

    /// Le bouton `nouveau` fait maintenant le travail `travail` ; celui qui le faisait prend le
    /// travail qu'avait `nouveau` (les deux s'échangent).
    pub fn donne(&mut self, travail: B, nouveau: B) {
        let ancien = self.bouton(travail);
        self.0.swap(nouveau as usize, ancien as usize);
    }

    /// La manette telle que le jeu la lit : chaque bouton fait son travail.
    pub fn applique(&self, pad: &Pad) -> Pad {
        if self.de_base() {
            return pad.clone();
        }
        pad.remapped(|b| self.travail(b))
    }

    pub fn de_base(&self) -> bool {
        self.0 == minelib_assets::PAD_MAP_BASE
    }
}

/// Qui fait une commande, dans la liste des réglages : un bouton, deux boutons, un stick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qui {
    Un(B),
    /// Le bouton gardé enfoncé (une autre action que sa tape).
    Tenu(B),
    Deux(B, B),
    StickGauche,
    StickDroit,
}

impl Qui {
    /// Son nom sur une manette de cette famille. (v520) Avec ses boutons changés de place
    /// (`carte`) : le nom du bouton qui fait ce travail.
    pub fn nom(self, kind: PadKind, carte: &Carte) -> String {
        let n = |b: B| carte.bouton(b).label(kind);
        match self {
            Qui::Un(b) => n(b).to_string(),
            Qui::Tenu(b) => format!("{} tenu", n(b)),
            Qui::Deux(a, b) => format!("{}, {}", n(a), n(b)),
            Qui::StickGauche => "stick gauche".to_string(),
            Qui::StickDroit => "stick droit".to_string(),
        }
    }

    /// (v520) Le travail qu'on peut donner à un autre bouton (une ligne des réglages qu'on
    /// touche) : celui d'un bouton seul ; ni les sticks, ni deux boutons à la fois.
    pub fn travail(self) -> Option<B> {
        match self {
            Qui::Un(b) | Qui::Tenu(b) => Some(b),
            _ => None,
        }
    }
}

/// Ce que fait chaque bouton en jeu, pour les réglages des commandes (la liste suit `jeu` : un
/// essai vérifie que chaque bouton y est, dans les deux modes). Vingt-cinq lettres au plus par
/// ligne : deux colonnes tiennent dans la fenêtre.
pub fn commandes(fps: bool) -> &'static [(Qui, &'static str)] {
    use Qui::*;
    if fps {
        &[
            (StickGauche, "Se déplacer"),
            (StickDroit, "Viser"),
            (Un(B::RT), "Tirer"),
            (Un(B::LT), "Lunette"),
            (Un(B::A), "Sauter"),
            (Un(B::B), "S'accroupir (tenu)"),
            (Un(B::X), "Recharger"),
            (Tenu(B::X), "Utiliser, ramasser"),
            (Un(B::Y), "Dernière arme"),
            (Un(B::RB), "Arme suivante"),
            (Un(B::LB), "Grenades"),
            (Un(B::Haut), "Bombe (vote : oui)"),
            (Un(B::Bas), "Couteau (vote : non)"),
            (Un(B::Gauche), "Acheter"),
            (Un(B::Droite), "Tchat, tenu : autres"),
            (Un(B::L3), "Parler (tenu)"),
            (Un(B::R3), "Signaler un endroit"),
            (Un(B::Menu), "Pause"),
            (Un(B::Vue), "Scores (tenu)"),
        ]
    } else {
        &[
            (StickGauche, "Se déplacer"),
            (StickDroit, "Regarder"),
            (Un(B::RT), "Casser, frapper"),
            (Un(B::LT), "Poser, utiliser"),
            (Un(B::A), "Sauter"),
            (Un(B::R3), "S'accroupir"),
            (Un(B::L3), "Courir"),
            (Un(B::X), "Prendre le bloc visé"),
            (Un(B::B), "Lâcher l'objet"),
            (Un(B::Y), "Inventaire"),
            (Deux(B::LB, B::RB), "Changer de case"),
            (Un(B::Droite), "Tchat"),
            (Un(B::Gauche), "Parler (tenu)"),
            (Un(B::Haut), "Changer de vue"),
            (Un(B::Bas), "Autres actions"),
            (Un(B::Menu), "Pause"),
            (Un(B::Vue), "Joueurs (tenu)"),
        ]
    }
}

/// Ce que fait la manette dans les menus et les interfaces, pour les réglages.
pub fn commandes_menus() -> &'static [(Qui, &'static str)] {
    use Qui::*;
    &[
        (StickGauche, "Déplacer le curseur"),
        (Un(B::A), "Cliquer"),
        (Un(B::X), "Clic droit"),
        (Deux(B::B, B::Menu), "Revenir"),
        (StickDroit, "Faire défiler"),
    ]
}

impl Sortie {
    /// Toutes les actions que la manette tient, et presse, à cette image (pour
    /// `Bindings::add_direct` : celles qui n'ont pas de touche réglée).
    pub fn actions(&self) -> (&[Action], &[Action]) {
        (&self.tenues, &self.pressees)
    }
}

/// Les lignes du menu des actions rares, par mode.
fn lignes(fps: bool) -> &'static [Ligne] {
    if fps {
        &[
            Ligne::Une(Action::FpsTeamChat),
            Ligne::Une(Action::FpsDrop),
            Ligne::Une(Action::FpsRebuy),
            Ligne::Une(Action::Debug),
            Ligne::Une(Action::FpsScreenshot),
        ]
    } else {
        &[
            Ligne::Zoom,
            Ligne::Joueurs,
            Ligne::Une(Action::Debug),
            Ligne::Une(Action::HideHud),
            Ligne::Une(Action::LightEditor),
            Ligne::Une(Action::Screenshot),
        ]
    }
}

/// Ce qu'écrit une ligne du menu.
fn nom(l: Ligne) -> &'static str {
    match l {
        Ligne::Une(Action::FpsScreenshot) => "Capture d'écran",
        Ligne::Une(Action::Debug) => "Infos (F3)",
        Ligne::Une(a) => a.label(),
        Ligne::Zoom => "Zoom",
        Ligne::Joueurs => "Liste des joueurs",
    }
}

/// Tient (et, si `presse`, presse pour cette image) la touche réglée pour `a`.
fn press(i: &mut Input, keys: &Bindings, a: Action, presse: bool) {
    match keys.get(a) {
        Some(Bind::Key(k)) => i.hold(k, presse),
        Some(Bind::Mouse(m)) => i.hold_mouse(m, presse),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad() -> Pad {
        Pad::default()
    }

    const BUILD: Cadre = Cadre {
        fps: false,
        vol: false,
        vote: false,
    };
    const FPS: Cadre = Cadre {
        fps: true,
        vol: false,
        vote: false,
    };

    /// Le stick ne commande rien près du milieu, puis monte jusqu'à 1 au bord, dans sa
    /// direction ; le stick gauche tient les touches de déplacement (huit directions), et le
    /// droit tourne la vue : lentement poussé un peu, vite à fond, vers le haut quand on le
    /// pousse vers le haut.
    #[test]
    fn les_sticks_bougent_et_regardent() {
        assert_eq!(stick((0.1, -0.1)), (0.0, 0.0));
        let fond = stick((1.0, 0.0));
        assert!((fond.0 - 1.0).abs() < 1e-5 && fond.1 == 0.0);
        let demi = stick((0.0, 0.59));
        assert!((demi.1 - 0.5).abs() < 1e-3);
        let mut m = Manette::default();
        let mut p = pad();
        p.left = (0.0, 1.0);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert_eq!(s.tenues, vec![Action::Forward]);
        p.left = (0.75, 0.75);
        let s = m.jeu(&p, &FPS, 0.016);
        assert!(s.tenues.contains(&Action::FpsForward) && s.tenues.contains(&Action::FpsRight));
        assert!(
            !s.tenues.contains(&Action::FpsWalk),
            "poussé loin : on court"
        );
        // FPS : poussé à moitié, on marche sans bruit.
        p.left = (0.0, -0.6);
        let s = m.jeu(&p, &FPS, 0.016);
        assert!(s.tenues.contains(&Action::FpsBack) && s.tenues.contains(&Action::FpsWalk));
        // La vue.
        p.left = (0.0, 0.0);
        p.right = (1.0, 0.0);
        let s = m.jeu(&p, &BUILD, 0.1);
        assert!((s.vue.0 - VUE_DEG_S.0 * 0.1).abs() < 1e-3 && s.vue.1 == 0.0);
        p.right = (0.0, 1.0);
        let s = m.jeu(&p, &BUILD, 0.1);
        assert!(s.vue.1 < 0.0, "pousser vers le haut regarde vers le haut");
        p.right = (0.59, 0.0);
        let lent = m.jeu(&p, &BUILD, 0.1).vue.0;
        assert!(
            lent > 0.0 && lent < VUE_DEG_S.0 * 0.1 * 0.3,
            "poussé un peu : lentement ({lent})"
        );
        // Par les touches réglées : la souris tourne d'autant de points que de degrés.
        let keys = Bindings::default();
        let s = Sortie {
            vue: (11.0, -2.2),
            molette: -1.0,
            tab: true,
            ..Sortie::default()
        };
        let i = Manette::entrees(&s, &Input::default(), &keys, 0.022);
        assert!((i.mouse_delta.0 - 500.0).abs() < 1e-3 && (i.mouse_delta.1 + 100.0).abs() < 1e-3);
        assert_eq!(i.scroll, -1.0);
        assert!(i.held(KeyCode::Tab));
    }

    /// Construction : les gâchettes cassent et posent, A saute, les sticks enfoncés font
    /// courir et accroupir (bascules ; en vol, le droit tenu descend), RB et LB changent de
    /// case, les autres boutons font leur action une fois.
    #[test]
    fn la_construction_a_la_manette() {
        let mut m = Manette::default();
        let mut p = pad();
        p.set_triggers(0.0, 1.0);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert!(s.tenues.contains(&Action::Attack) && s.pressees.contains(&Action::Attack));
        p.end_frame();
        p.set_triggers(1.0, 1.0);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert!(s.tenues.contains(&Action::Attack) && !s.pressees.contains(&Action::Attack));
        assert!(s.pressees.contains(&Action::Use) && s.tenues.contains(&Action::Use));
        p.end_frame();
        p.set_triggers(0.0, 0.0);
        for (b, a) in [
            (B::X, Action::Pick),
            (B::B, Action::Drop),
            (B::Y, Action::Inventory),
            (B::Droite, Action::Chat),
            (B::Haut, Action::Perspective),
        ] {
            p.set(b, true);
            let s = m.jeu(&p, &BUILD, 0.016);
            assert_eq!(s.pressees, vec![a], "{b:?}");
            p.end_frame();
            let s = m.jeu(&p, &BUILD, 0.016);
            assert!(s.pressees.is_empty(), "{b:?} tenu ne se répète pas");
            p.set(b, false);
        }
        // Sauter se tient.
        p.set(B::A, true);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert!(s.tenues.contains(&Action::Jump) && s.pressees.contains(&Action::Jump));
        p.end_frame();
        p.set(B::A, false);
        // RB : la case suivante ; LB : la précédente.
        p.set(B::RB, true);
        assert_eq!(m.jeu(&p, &BUILD, 0.016).molette, -1.0);
        p.end_frame();
        p.set(B::RB, false);
        p.set(B::LB, true);
        assert_eq!(m.jeu(&p, &BUILD, 0.016).molette, 1.0);
        p.end_frame();
        p.set(B::LB, false);
        // S'accroupir : une pression accroupit, une autre relève.
        p.set(B::R3, true);
        assert!(m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sneak));
        p.end_frame();
        p.set(B::R3, false);
        assert!(
            m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sneak),
            "lâché : toujours accroupi"
        );
        p.set(B::R3, true);
        assert!(!m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sneak));
        p.end_frame();
        // En vol : tenu, on descend ; lâché, plus rien.
        let vol = Cadre { vol: true, ..BUILD };
        assert!(m.jeu(&p, &vol, 0.016).tenues.contains(&Action::Sneak));
        p.set(B::R3, false);
        assert!(!m.jeu(&p, &vol, 0.016).tenues.contains(&Action::Sneak));
        // Courir : le stick gauche enfoncé, tant qu'on avance.
        p.left = (0.0, 1.0);
        p.set(B::L3, true);
        assert!(m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sprint));
        p.end_frame();
        p.set(B::L3, false);
        assert!(m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sprint));
        p.left = (0.0, 0.0);
        assert!(!m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sprint));
        p.left = (0.0, 1.0);
        assert!(
            !m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Sprint),
            "arrêté : la course tombe"
        );
        // Parler : tant que la croix gauche est tenue. Menu : Échap. Vue : Tab.
        p.left = (0.0, 0.0);
        p.set(B::Gauche, true);
        p.set(B::Menu, true);
        p.set(B::Vue, true);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert!(s.tenues.contains(&Action::Talk) && s.echap && s.tab);
    }

    /// FPS : les gâchettes tirent et visent, B s'accroupit tant qu'il est tenu, X recharge
    /// d'une tape et utilise quand on le garde, la croix prend la bombe et le couteau, ou vote
    /// quand un vote attend.
    #[test]
    fn le_fps_a_la_manette() {
        let mut m = Manette::default();
        let mut p = pad();
        p.set_triggers(1.0, 1.0);
        p.set(B::B, true);
        let s = m.jeu(&p, &FPS, 0.016);
        for a in [Action::FpsFire, Action::FpsScope, Action::FpsDuck] {
            assert!(s.tenues.contains(&a) && s.pressees.contains(&a), "{a:?}");
        }
        p.end_frame();
        p.set_triggers(0.0, 0.0);
        p.set(B::B, false);
        assert!(m.jeu(&p, &FPS, 0.016).tenues.is_empty());
        // X : une tape recharge, au relâchement.
        p.set(B::X, true);
        assert!(m.jeu(&p, &FPS, 0.016).pressees.is_empty());
        p.end_frame();
        p.set(B::X, false);
        assert_eq!(m.jeu(&p, &FPS, 0.016).pressees, vec![Action::FpsReload]);
        // X tenu : utiliser (pressé une fois, puis tenu), et pas de rechargement en lâchant.
        p.set(B::X, true);
        m.jeu(&p, &FPS, 0.016);
        p.end_frame();
        let s = m.jeu(&p, &FPS, X_TENU_S);
        assert!(s.pressees.contains(&Action::FpsUse) && s.tenues.contains(&Action::FpsUse));
        let s = m.jeu(&p, &FPS, 0.5);
        assert!(s.tenues.contains(&Action::FpsUse) && !s.pressees.contains(&Action::FpsUse));
        p.set(B::X, false);
        assert!(m.jeu(&p, &FPS, 0.016).pressees.is_empty());
        for (b, a) in [
            (B::Y, Action::FpsLastWeapon),
            (B::RB, Action::FpsNextWeapon),
            (B::LB, Action::FpsGrenade),
            (B::Bas, Action::FpsKnife),
            (B::Gauche, Action::FpsBuy),
            (B::R3, Action::FpsPing),
        ] {
            p.set(b, true);
            assert_eq!(m.jeu(&p, &FPS, 0.016).pressees, vec![a], "{b:?}");
            p.end_frame();
            p.set(b, false);
            m.jeu(&p, &FPS, 0.016);
        }
        // La bombe : prise, et tenue (elle se pose en gardant la croix haut).
        p.set(B::Haut, true);
        let s = m.jeu(&p, &FPS, 0.016);
        assert!(s.pressees.contains(&Action::FpsBomb) && s.tenues.contains(&Action::FpsBomb));
        p.end_frame();
        p.set(B::Haut, false);
        // Un vote attend : la croix vote.
        let vote = Cadre { vote: true, ..FPS };
        p.set(B::Haut, true);
        assert_eq!(m.jeu(&p, &vote, 0.016).pressees, vec![Action::FpsVoteYes]);
        p.end_frame();
        p.set(B::Haut, false);
        p.set(B::Bas, true);
        assert_eq!(m.jeu(&p, &vote, 0.016).pressees, vec![Action::FpsVoteNo]);
        p.end_frame();
        p.set(B::Bas, false);
        // Le micro : tant que le stick gauche est enfoncé.
        p.set(B::L3, true);
        assert!(m.jeu(&p, &FPS, 0.016).tenues.contains(&Action::FpsVoice));
        p.end_frame();
        p.set(B::L3, false);
        // La croix droite : une tape, le tchat ; tenue, le menu.
        p.set(B::Droite, true);
        m.jeu(&p, &FPS, 0.016);
        p.end_frame();
        p.set(B::Droite, false);
        assert_eq!(m.jeu(&p, &FPS, 0.016).pressees, vec![Action::FpsChat]);
        p.set(B::Droite, true);
        m.jeu(&p, &FPS, 0.016);
        p.end_frame();
        assert!(!m.menu_ouvert());
        m.jeu(&p, &FPS, DROITE_TENUE_S);
        assert!(m.menu_ouvert());
        p.set(B::Droite, false);
        assert!(
            m.jeu(&p, &FPS, 0.016).pressees.is_empty(),
            "pas de tchat en lâchant"
        );
    }

    /// Le menu des actions rares : la croix choisit, A fait l'action et le referme, B le
    /// referme ; pendant qu'il est ouvert, A ne saute pas, mais on bouge et on regarde encore.
    #[test]
    fn le_menu_des_actions_rares() {
        let mut m = Manette::default();
        let mut p = pad();
        p.set(B::Bas, true);
        m.jeu(&p, &BUILD, 0.016);
        assert!(m.menu_ouvert());
        p.end_frame();
        p.set(B::Bas, false);
        // Descendre de deux lignes : « Infos (F3) ».
        for _ in 0..2 {
            p.set(B::Bas, true);
            m.jeu(&p, &BUILD, 0.016);
            p.end_frame();
            p.set(B::Bas, false);
        }
        p.left = (0.0, 1.0);
        p.set(B::A, true);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert_eq!(s.pressees, vec![Action::Debug]);
        assert!(s.tenues.contains(&Action::Forward) && !s.tenues.contains(&Action::Jump));
        assert!(!m.menu_ouvert());
        p.end_frame();
        p.set(B::A, false);
        p.left = (0.0, 0.0);
        // Le zoom : une bascule.
        p.set(B::Bas, true);
        m.jeu(&p, &BUILD, 0.016);
        p.end_frame();
        p.set(B::Bas, false);
        p.set(B::A, true);
        m.jeu(&p, &BUILD, 0.016);
        p.end_frame();
        p.set(B::A, false);
        assert!(m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Zoom));
        // B referme sans rien faire.
        p.set(B::Bas, true);
        m.jeu(&p, &BUILD, 0.016);
        p.end_frame();
        p.set(B::Bas, false);
        p.set(B::B, true);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert!(!m.menu_ouvert() && !s.pressees.contains(&Action::Drop));
        // Toutes les lignes ont un nom, dans les deux modes.
        for fps in [false, true] {
            for l in lignes(fps) {
                assert!(!nom(*l).is_empty());
            }
        }
    }

    /// Dans un menu : le stick gauche déplace le curseur (sans sortir de la fenêtre), A clique,
    /// X fait le clic droit, B fait Échap, le stick droit fait défiler par crans ; sans s'être
    /// servi de la manette, rien ; une touche du clavier rend la main à la souris.
    #[test]
    fn le_curseur_des_menus() {
        let size = (1280.0, 720.0);
        let mut m = Manette::default();
        let mut entree = Input::default();
        entree.pad = Some(pad());
        m.suit(&entree, PlayStyle::Auto);
        assert!(
            m.interface(&entree, size, 0.016).is_none(),
            "manette posée : la souris garde la main"
        );
        let mut p = pad();
        p.left = (1.0, 0.0);
        entree.pad = Some(p.clone());
        m.suit(&entree, PlayStyle::Auto);
        let i = m.interface(&entree, size, 0.1).unwrap();
        let (x, y) = i.cursor.unwrap();
        assert!(x > 640.0 + 50.0 && (y - 360.0).abs() < 1e-3, "{x} {y}");
        // Longtemps à droite : au bord, pas dehors.
        let i = m.interface(&entree, size, 10.0).unwrap();
        assert_eq!(i.cursor.unwrap().0, 1279.0);
        // Vers le haut : y diminue.
        p.left = (0.0, 1.0);
        entree.pad = Some(p.clone());
        let i = m.interface(&entree, size, 0.1).unwrap();
        assert!(i.cursor.unwrap().1 < 360.0);
        // A : le clic gauche, pressé puis tenu, puis relâché là où il a commencé (la règle des
        // boutons : un bouton sous le curseur agit au relâcher).
        p.left = (0.0, 0.0);
        p.set(B::A, true);
        entree.pad = Some(p.clone());
        let i = m.interface(&entree, size, 0.016).unwrap();
        assert!(i.mouse_pressed(Mouse::Left) && i.mouse_held(Mouse::Left));
        let la = i.cursor.unwrap();
        assert_eq!(i.mouse_pressed_at(Mouse::Left), Some(la));
        p.end_frame();
        entree.pad = Some(p.clone());
        let i = m.interface(&entree, size, 0.016).unwrap();
        assert!(!i.mouse_pressed(Mouse::Left) && i.mouse_held(Mouse::Left));
        assert_eq!(i.mouse_pressed_at(Mouse::Left), Some(la));
        p.set(B::A, false);
        entree.pad = Some(p.clone());
        let i = m.interface(&entree, size, 0.016).unwrap();
        assert!(i.mouse_released(Mouse::Left) && !i.mouse_held(Mouse::Left));
        assert!(i.released_on(Mouse::Left, la.0 - 5.0, la.1 - 5.0, 10.0, 10.0));
        // Relâché ailleurs (le curseur a bougé pendant l'appui) : aucun bouton n'agit.
        p.set(B::A, true);
        entree.pad = Some(p.clone());
        m.interface(&entree, size, 0.016);
        p.end_frame();
        // (Vers la gauche : le curseur est déjà au bord droit.)
        p.left = (-1.0, 0.0);
        entree.pad = Some(p.clone());
        m.interface(&entree, size, 0.2);
        p.left = (0.0, 0.0);
        p.set(B::A, false);
        entree.pad = Some(p.clone());
        let i = m.interface(&entree, size, 0.016).unwrap();
        let (x, y) = i.cursor.unwrap();
        assert!(i.mouse_released(Mouse::Left));
        assert!(!i.released_on(Mouse::Left, x - 5.0, y - 5.0, 10.0, 10.0));
        // A déjà enfoncé en arrivant dans le menu : pas de clic, ni à l'appui, ni au relâcher.
        let mut m2 = Manette::default();
        let mut q = pad();
        q.set(B::A, true);
        q.end_frame();
        let mut e2 = Input::default();
        e2.pad = Some(q.clone());
        m2.suit(&e2, PlayStyle::Auto);
        let i = m2.interface(&e2, size, 0.016).unwrap();
        assert!(!i.mouse_held(Mouse::Left));
        q.set(B::A, false);
        e2.pad = Some(q.clone());
        let i = m2.interface(&e2, size, 0.016).unwrap();
        assert!(!i.mouse_released(Mouse::Left));
        p.end_frame();
        p.set(B::X, true);
        p.set(B::B, true);
        entree.pad = Some(p.clone());
        let i = m.interface(&entree, size, 0.016).unwrap();
        assert!(
            i.mouse_pressed(Mouse::Right)
                && i.pressed(KeyCode::Escape)
                && !i.mouse_held(Mouse::Left)
        );
        // Le stick droit : la molette, par crans.
        p.end_frame();
        p.set(B::X, false);
        p.set(B::B, false);
        p.right = (0.0, 1.0);
        entree.pad = Some(p.clone());
        let mut crans = 0.0;
        for _ in 0..10 {
            crans += m.interface(&entree, size, 0.05).unwrap().scroll;
        }
        assert!((crans - (MOLETTE_S * 0.5).trunc()).abs() <= 1.0, "{crans}");
        assert_eq!(crans.fract(), 0.0);
        // Une touche du clavier : la manette ne commande plus le curseur.
        let mut clavier = Input::default();
        clavier.pad = Some(pad());
        clavier.hold(KeyCode::KeyA, true);
        m.suit(&clavier, PlayStyle::Auto);
        assert!(!m.vue() && m.interface(&clavier, size, 0.016).is_none());
    }

    /// La façon de jouer fixée (« une option pour pouvoir désactiver que le jeu change de mode
    /// clavier-souris / manette automatiquement ») : « Manette », le jeu y reste même quand on
    /// touche le clavier ; « Clavier-souris » et « Tactile », la manette ne prend jamais la
    /// main ; « Manette » sans manette branchée : comme en automatique.
    #[test]
    fn la_facon_de_jouer_fixee_ne_change_pas_toute_seule() {
        let mut clavier = Input::default();
        clavier.pad = Some(pad());
        clavier.hold(KeyCode::KeyA, true);
        let mut m = Manette::default();
        m.suit(&clavier, PlayStyle::Pad);
        assert!(
            m.vue(),
            "fixée sur la manette : une touche du clavier n'y change rien"
        );
        let mut pousse = pad();
        pousse.left = (1.0, 0.0);
        let mut a_la_manette = Input::default();
        a_la_manette.pad = Some(pousse);
        for style in [PlayStyle::Keyboard, PlayStyle::Touch] {
            let mut m = Manette::default();
            m.suit(&a_la_manette, style);
            assert!(!m.vue(), "{style:?} : la manette ne prend pas la main");
        }
        // Sans manette branchée : automatique en attendant.
        assert_eq!(facon(PlayStyle::Pad, false), PlayStyle::Auto);
        assert_eq!(facon(PlayStyle::Pad, true), PlayStyle::Pad);
        assert_eq!(facon(PlayStyle::Keyboard, false), PlayStyle::Keyboard);
        let mut sans = Input::default();
        sans.hold(KeyCode::KeyA, true);
        let mut m = Manette::default();
        m.suit(&sans, PlayStyle::Pad);
        assert!(!m.vue());
        // Les réglages s'ouvrent sur la page de ce dont on se sert.
        assert_eq!(
            Onglet::premier(PlayStyle::Auto, true, true),
            Onglet::Manette
        );
        assert_eq!(
            Onglet::premier(PlayStyle::Auto, false, true),
            Onglet::Tactile
        );
        assert_eq!(
            Onglet::premier(PlayStyle::Auto, false, false),
            Onglet::Clavier
        );
        assert_eq!(
            Onglet::premier(PlayStyle::Keyboard, true, true),
            Onglet::Clavier
        );
        assert_eq!(
            Onglet::premier(PlayStyle::Touch, true, false),
            Onglet::Tactile
        );
        // Échap et les touches de fonction restent au clavier, pas les autres.
        assert!(
            touche_gardee(KeyCode::Escape)
                && touche_gardee(KeyCode::F3)
                && touche_gardee(KeyCode::F11)
        );
        assert!(
            !touche_gardee(KeyCode::KeyW)
                && !touche_gardee(KeyCode::Space)
                && !touche_gardee(KeyCode::Enter)
        );
    }

    /// La liste des réglages dit ce que fait chaque bouton, dans les deux modes : aucun bouton
    /// n'y manque, aucun n'y est deux fois, et chacun fait bien quelque chose dans le jeu.
    #[test]
    fn les_reglages_disent_ce_que_fait_chaque_bouton() {
        for fps in [false, true] {
            let liste = commandes(fps);
            let mut vus = Vec::new();
            for (qui, quoi) in liste {
                assert!(!quoi.is_empty());
                match qui {
                    Qui::Un(b) => vus.push(*b),
                    Qui::Deux(a, b) => vus.extend([*a, *b]),
                    // (Un bouton tenu a aussi sa ligne de bouton tapé.)
                    Qui::Tenu(b) => assert!(liste.iter().any(|(q, _)| *q == Qui::Un(*b))),
                    Qui::StickGauche | Qui::StickDroit => {}
                }
            }
            for b in B::ALL {
                assert_eq!(
                    vus.iter().filter(|v| **v == b).count(),
                    1,
                    "{b:?} (fps : {fps})"
                );
            }
            assert!(liste.iter().any(|(q, _)| *q == Qui::StickGauche));
            assert!(liste.iter().any(|(q, _)| *q == Qui::StickDroit));
            // Chaque bouton, seul, enfoncé puis gardé puis relâché : le jeu en fait quelque chose.
            let cadre = Cadre { fps, ..BUILD };
            for b in B::ALL {
                let mut m = Manette::default();
                let mut p = pad();
                p.left = (0.0, 1.0);
                let rien = m.jeu(&p, &cadre, 0.016);
                if matches!(b, B::LT | B::RT) {
                    p.set_triggers(
                        if b == B::LT { 1.0 } else { 0.0 },
                        if b == B::RT { 1.0 } else { 0.0 },
                    );
                } else {
                    p.set(b, true);
                }
                let mut fait = m.jeu(&p, &cadre, 0.016) != rien || m.menu_ouvert();
                p.end_frame();
                fait |= m.jeu(&p, &cadre, 0.5) != rien || m.menu_ouvert();
                p.set(b, false);
                p.set_triggers(0.0, 0.0);
                fait |= m.jeu(&p, &cadre, 0.016) != rien;
                assert!(fait, "{b:?} ne fait rien (fps : {fps})");
            }
        }
        // Les noms suivent la manette.
        let base = Carte::default();
        assert_eq!(Qui::Un(B::A).nom(PadKind::PlayStation, &base), "Croix");
        assert_eq!(Qui::Deux(B::LB, B::RB).nom(PadKind::Xbox, &base), "LB, RB");
        // Tout tient dans ses colonnes : treize lettres pour un nom, vingt-cinq pour ce qu'il
        // fait, sur chaque famille de manette.
        for kind in [PadKind::Xbox, PadKind::PlayStation, PadKind::Switch] {
            for (qui, quoi) in commandes(false)
                .iter()
                .chain(commandes(true))
                .chain(commandes_menus())
            {
                let nom = qui.nom(kind, &base);
                assert!(nom.chars().count() <= 13, "{nom}");
                assert!(quoi.chars().count() <= 25, "{quoi}");
            }
        }
    }

    /// (v520) Changer les boutons : le bouton choisi prend le travail, celui qui l'avait prend
    /// le sien (rien ne se perd) ; la manette lue par le jeu suit, et les noms aussi.
    #[test]
    fn changer_un_bouton_echange_deux_boutons() {
        let mut c = Carte::default();
        // Sauter (A) sur B.
        c.donne(B::A, B::B);
        assert_eq!((c.bouton(B::A), c.bouton(B::B)), (B::B, B::A));
        assert_eq!((c.travail(B::B), c.travail(B::A)), (B::A, B::B));
        let mut pad = Pad::default();
        pad.set(B::B, true);
        let lu = c.applique(&pad);
        assert!(lu.pressed(B::A) && lu.held(B::A) && !lu.held(B::B));
        assert_eq!(Qui::Un(B::A).nom(PadKind::Xbox, &c), "B");
        // Chaque travail a toujours un bouton, une seule fois.
        c.donne(B::RT, B::A);
        c.donne(B::Menu, B::RT);
        let mut vus: Vec<B> = B::ALL.iter().map(|b| c.travail(*b)).collect();
        vus.sort_by_key(|b| *b as u8);
        assert_eq!(vus, B::ALL.to_vec());
        // Donner un travail au bouton qui l'a déjà : rien ne change.
        let avant = c;
        c.donne(B::X, c.bouton(B::X));
        assert_eq!(c, avant);
        assert!(Carte::default().de_base() && !c.de_base());
    }

    /// En sortant d'un menu, les boutons encore enfoncés ne font rien dans le jeu (A sur
    /// « Reprendre » ne saute pas) tant qu'ils ne sont pas relâchés ; on bouge déjà.
    #[test]
    fn les_boutons_qui_ferment_un_menu_ne_jouent_pas() {
        let mut m = Manette::default();
        let mut p = pad();
        m.lache();
        p.set(B::A, true);
        p.left = (0.0, 1.0);
        let s = m.jeu(&p, &BUILD, 0.016);
        assert_eq!(s.tenues, vec![Action::Forward]);
        assert!(s.pressees.is_empty());
        p.end_frame();
        assert!(!m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Jump));
        p.set(B::A, false);
        m.jeu(&p, &BUILD, 0.016);
        p.set(B::A, true);
        assert!(m.jeu(&p, &BUILD, 0.016).tenues.contains(&Action::Jump));
    }
}
