//! (v490) Les commandes tactiles en jeu (téléphone, tablette, écran tactile de PC), telles que
//! Viendax les a demandées le 12 décembre : « il manque 2 joysticks visuels transparents ; voir
//! comment mettre en place le jump et le sneak de la manière la plus intuitive possible pour le
//! joueur ; un bouton pause, celui du tchat, un bouton info (F3), un bouton pour changer de
//! caméra (F5 en build, sinon pas de bouton pour ça), un bouton menu d'achat en FPS quand on
//! peut acheter » ; et, en construction : « si on touche nettement un endroit où on peut poser
//! un bloc, pose le bloc ; si on appuie un peu nettement puis qu'on reste sur la hitbox du
//! bloc, ça commence à casser ; si je reste appuyé, ça commence directement à casser le bloc
//! suivant sans attendre ». (v491) Et : « la compatibilité manette et tactile doit être la même
//! et être dispo aussi sur PC », « les appareils mobiles ne doivent pas être laissés pour
//! compte » : tout ce qu'on fait au clavier se fait au doigt, FPS compris (tirer, lunette,
//! recharger, armes, scores, votes, micro), et un menu « … » tient les actions rares.
//!
//! La plateforme donne les doigts tels quels (`Input::fingers`) ; ce module en fait ce que le
//! jeu lit déjà : des actions tenues ou pressées (`keys::Action`, par les touches réglées et,
//! pour celles qui n'en ont pas, directement : `Bindings::set_direct`), la rotation de la vue,
//! et l'endroit de l'écran visé par le doigt (le bloc posé ou cassé est celui qu'on touche, pas
//! celui du centre de l'écran). Rien d'autre ne change dans le jeu : une manette ou un clavier
//! branchés au téléphone continuent de jouer comme sur PC.
//!
//! Les gestes :
//! - moitié gauche : le joystick apparaît sous le pouce, là où il se pose ; poussé loin en
//!   avant, on court (construction) ; à peine poussé, on marche sans bruit (FPS) ;
//! - moitié droite : un joystick (v513 : sa base reste où le pouce s'est posé) ; poussé, la vue
//!   tourne tant qu'il l'est (sa vitesse : Commandes → Tactile) ;
//! - construction, moitié droite, une tape nette (brève, sans glisser) : poser ou utiliser à
//!   l'endroit touché ; rester appuyé sans glisser : casser le bloc touché, puis le suivant
//!   tant que le doigt reste posé (il peut se promener sur les blocs sans que la vue tourne) ;
//! - FPS : le bouton « tirer » (glisser dessus vise en tirant), la lunette, recharger, changer
//!   d'arme, « utiliser » (la main : ramasser, désamorcer, une porte) ; la barre des armes en
//!   bas se touche comme la barre d'objets ;
//! - « sauter » : tenu, on saute ; deux tapes, on vole (comme deux fois Espace) ; en vol, on
//!   monte ;
//! - « s'accroupir » : une tape accroupit, une tape relève (un pouce ne peut pas rester dessus
//!   en bougeant et en regardant) ; en vol, tenu, on descend ;
//! - le micro : une tape l'ouvre, une tape le ferme (on ne tient pas un bouton en visant).
//!
//! Les tailles sont en « dp » (1/160 de pouce, la mesure d'Android ; le point d'un iPhone vaut
//! presque autant) : un bouton fait la même taille sous le pouce sur tous les écrans (voir le
//! standard mobile du projet : au moins 9 mm pour les boutons du jeu).

use crate::keys::{Action, Bind, Bindings};
use minelib_platform::{Finger, FingerPhase, Input, KeyCode};
use minelib_render::Ui;

/// Une tape : le doigt relevé avant tant de secondes…
const TAPE_S: f32 = 0.28;
/// … sans avoir glissé de plus de tant de dp (un doigt posé tremble de quelques pixels).
const TAPE_DP: f32 = 12.0;
/// Rester appuyé tant de secondes sans glisser : on casse.
const APPUI_S: f32 = 0.28;
/// Rayon du joystick (dp) : le pouce poussé jusque-là avance à fond.
const MANCHE_DP: f32 = 56.0;
/// En deçà de cette part du rayon, le joystick ne commande rien.
const MANCHE_MORT: f32 = 0.22;
/// (v491) Construction : le pouce poussé en avant au-delà de tant de fois le rayon : on court.
const COURSE: f32 = 1.45;
/// (v491) FPS : le joystick poussé de moins que cette part : on marche (sans bruit).
const MARCHE_LENTE: f32 = 0.6;
/// (v513) Le joystick de droite, poussé à fond : la vue tourne de tant de degrés par seconde,
/// de côté et de haut en bas, à la vitesse x1 des commandes (`Cadre::vue_vitesse`, autant que le
/// stick droit d'une manette ; (v526) x1 de base, au lieu de x2).
const VUE_DEG_S: (f32, f32) = (150.0, 95.0);
/// (v513) En deçà de cette part de son rayon, le joystick de droite ne tourne pas la vue.
const VUE_MORT: f32 = 0.12;
/// (v526) Le rond de « sauter et s'accroupir à la fois » : tant du rayon des deux gros boutons.
const LES_DEUX_PART: f32 = 0.8;
/// Rayon des gros boutons (sauter, s'accroupir), du bouton « tirer », des moyens (lunette,
/// achat) et des petits (pause, tchat, infos…), en dp. 30 dp de rayon : 9,5 mm de large.
const GROS_DP: f32 = 30.0;
const TIR_DP: f32 = 38.0;
const MOYEN_DP: f32 = 26.0;
const PETIT_DP: f32 = 22.0;
/// Écart entre deux boutons, et marge aux bords sûrs de l'écran (dp).
const ECART_DP: f32 = 12.0;
/// (v528) L'écart en plus entre « sauter » et « s'accroupir » (dp) : « écarte à peine plus les
/// deux ronds principaux, vraiment très peu […] vers gauche et droite » (Viendax, 13 décembre),
/// pour le rond des deux à la fois entre eux.
const ECART_DEUX_DP: f32 = 4.0;
/// (v491) Le menu « … » : largeur et hauteur d'une ligne, écart entre deux (dp).
const LIGNE_L_DP: f32 = 190.0;
const LIGNE_H_DP: f32 = 44.0;
const LIGNE_ECART_DP: f32 = 4.0;

/// Les boutons à l'écran.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bouton {
    Saut,
    Accroupi,
    Pause,
    Tchat,
    Infos,
    /// Changer de caméra (F5) : en construction seulement.
    Camera,
    /// Le menu d'achat : en FPS, seulement quand on peut acheter.
    Achat,
    /// L'inventaire : en construction.
    Sac,
    /// (v491) FPS : tirer (tenu ; glisser dessus vise).
    Tir,
    /// (v491) FPS : la lunette, le zoom de l'arme.
    Lunette,
    /// (v491) FPS : recharger.
    Recharge,
    /// (v491) FPS : la dernière arme (comme la touche A / Q).
    Arme,
    /// (v491) FPS : utiliser (la main : ramasser une arme, désamorcer en restant dessus, ouvrir
    /// une porte, prendre la place d'un bot).
    Utiliser,
    /// (v491) Le micro : une tape l'ouvre, une tape le ferme.
    Micro,
    /// (v491) FPS : les scores, tant que le doigt reste (comme Tab).
    Scores,
    /// (v491) FPS : signaler à l'équipe ce qu'on regarde.
    Ping,
    /// (v491) FPS : les deux boutons d'un vote, tant qu'on peut voter.
    Oui,
    Non,
    /// (v491) Le menu « … » des actions rares.
    Plus,
    /// (v492) Construction : la télé devant soi en plein écran (« un bouton donc pour mettre
    /// l'écran en plein écran sur mobile »), tant qu'il y en a une à portée.
    Tele,
    /// (v526) Sauter et s'accroupir à la fois, entre les deux boutons : « si je clique au milieu
    /// de sneak et jump, sur un rond qui passe derrière les deux autres, qu'on ne voit pas
    /// derrière les deux autres, et qui a une bordure 2 fois moins épaisse, un logo + en bas à
    /// droite de ce rond pour indiquer que ça additionne les actions » (Viendax, 13 décembre).
    /// Tenu : sauter et accroupi (le saut accroupi du FPS), sans toucher à la bascule de
    /// « s'accroupir ». Le dernier de la liste (`disposition`) : les deux autres passent devant.
    /// (v528) Le « + » en haut à gauche du rond (`place_du_plus`), et les deux autres un peu
    /// plus écartés (`ECART_DEUX_DP`).
    SautAccroupi,
}

/// (v491) Un endroit de l'interface du jeu qui se touche (la barre des armes du FPS) : son
/// rectangle (x, y, largeur, hauteur, en pixels) et l'action pressée.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub rect: [f32; 4],
    pub action: Action,
}

/// Ce que le jeu dit aux commandes à chaque image.
#[derive(Clone, Debug, PartialEq)]
pub struct Cadre {
    /// Taille de l'écran (pixels).
    pub size: (f32, f32),
    /// Bords sûrs (gauche, haut, droite, bas), en pixels : rien n'y est posé.
    pub bords: [f32; 4],
    /// Pixels par dp.
    pub dp: f32,
    /// Mode FPS (sinon : construction).
    pub fps: bool,
    /// FPS : on peut acheter maintenant.
    pub achat: bool,
    /// Le joueur vole (sauter monte, s'accroupir descend).
    pub vol: bool,
    /// Construction : la barre d'objets à l'écran (x, y, largeur d'une case, nombre de cases).
    pub barre: Option<(f32, f32, f32, usize)>,
    /// (v491) FPS : un vote attend notre voix ; la hauteur (pixels) sous son panneau, à
    /// gauche : les boutons oui et non s'y posent.
    pub vote: Option<f32>,
    /// (v491) Ce qui se touche dans l'interface du jeu (les armes du FPS).
    pub zones: Vec<Zone>,
    /// (v491) FPS : il y a quelque chose à utiliser ici (une arme au sol, la bombe à
    /// désamorcer, un bot dont on peut prendre la place) : le bouton « utiliser » s'allume.
    pub utiliser: bool,
    /// (v491) L'interface est masquée (F1 au clavier) : rien ne se dessine, sauf le bouton
    /// « … », à peine visible, pour pouvoir la remettre ; les gestes continuent.
    pub discret: bool,
    /// (v492) Construction : une télé dont on voit l'image est devant soi, à portée : le
    /// bouton « plein écran ».
    pub tele: bool,
    /// (v513) La vitesse de la vue au doigt (Commandes → Tactile ; (v526) x1 de base) : le
    /// joystick de droite, et le doigt qui vise en glissant sur « tirer » ou la lunette.
    pub vue_vitesse: f32,
    /// (v518) La taille des boutons (Commandes → Tactile ; 0,75 à 1,5 ; 1 de base).
    pub taille: f32,
    /// (v518) Gaucher (Commandes → Tactile) : tout est retourné de gauche à droite (le
    /// joystick de marche à droite, la vue et les boutons à gauche).
    pub gaucher: bool,
    /// (v518) Ce cadre est celui d'un gaucher vu dans le miroir (`Cadre::miroir`) : ce qui
    /// reste à sa place à l'écran (les boutons d'un vote, sous son panneau à gauche) s'y range
    /// retourné.
    pub miroir: bool,
}

impl Cadre {
    /// (v518) Le même cadre vu dans un miroir (de gauche à droite) : les commandes d'un gaucher
    /// se calculent comme celles d'un droitier dans ce cadre-là (`Tactile::image`, `dessine`).
    pub fn miroir(&self) -> Cadre {
        let w = self.size.0;
        let mut m = self.clone();
        m.gaucher = false;
        m.miroir = true;
        m.bords = [self.bords[2], self.bords[1], self.bords[0], self.bords[3]];
        m.barre = self
            .barre
            .map(|(x, y, case, n)| (w - x - case * n as f32, y, case, n));
        for z in &mut m.zones {
            z.rect[0] = w - z.rect[0] - z.rect[2];
        }
        m
    }
}

/// Ce que les doigts demandent pour cette image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sortie {
    /// Le joystick : à droite (−1 à 1), en avant (−1 à 1).
    pub marche: (f32, f32),
    /// (v505) Où se sont posés, à cette image, les pouces qui commencent un joystick (le
    /// déplacement, ou la vue) : la forme des gestes (`familles::Gestes`).
    pub departs: Vec<(f32, f32)>,
    /// Rotation de la vue (pixels de glissé, comme ceux d'une souris).
    pub vue: (f32, f32),
    /// (v513) Rotation de la vue en degrés (de côté, de haut en bas) : le joystick de droite.
    pub vue_deg: (f32, f32),
    /// Une tape nette, ici (pixels) : poser ou utiliser à cet endroit.
    pub tape: Option<(f32, f32)>,
    /// Le doigt reste appuyé ici : casser à cet endroit.
    pub appui: Option<(f32, f32)>,
    /// Première image de cet appui.
    pub appui_debut: bool,
    /// « Sauter » tenu, et pressé à cette image.
    pub saut: bool,
    pub saut_presse: bool,
    /// « S'accroupir » tenu (bascule à terre, bouton tenu en vol), et pressé à cette image.
    pub accroupi: bool,
    pub accroupi_presse: bool,
    /// Boutons touchés à cette image (pause, tchat, infos, caméra, achat, sac).
    pub boutons: Vec<Bouton>,
    /// Case de la barre d'objets touchée.
    pub case: Option<usize>,
    /// (v491) Les autres actions tenues à cette image (tirer, lunette, micro, courir, zoom…)
    /// et pressées à cette image (recharger, changer d'arme, voter, une arme touchée…).
    pub tenues: Vec<Action>,
    pub pressees: Vec<Action>,
    /// (v491) La liste des joueurs ou les scores tenus (comme Tab).
    pub tab: bool,
}

/// Le pouce de droite, depuis qu'il s'est posé.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pouce {
    id: u64,
    depart: (f32, f32),
    pos: (f32, f32),
    age: f32,
    etat: Etat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Etat {
    /// Posé depuis peu, sans avoir glissé : une tape, un appui ou un glissé, on ne sait pas
    /// encore.
    Indecis,
    /// Il a glissé : il tourne la vue.
    Regarde,
    /// Il est resté sans glisser : il casse.
    Appuie,
}

/// (v491) Une ligne du menu « … ».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ligne {
    /// Une action pressée une fois ; le menu se referme.
    Une(Action),
    /// Le zoom : une tape le met, une tape l'enlève.
    Zoom,
    /// La liste des joueurs (Tab) : une tape la montre, une tape la cache.
    Joueurs,
}

/// Les commandes tactiles d'une partie.
#[derive(Default)]
pub struct Tactile {
    /// Le pouce du joystick : doigt, où il s'est posé, où il est.
    manche: Option<(u64, (f32, f32), (f32, f32))>,
    pouce: Option<Pouce>,
    /// Doigts posés sur un bouton, et où ils sont (un doigt sur « tirer » vise en glissant).
    tenus: Vec<(u64, Bouton, (f32, f32))>,
    /// Accroupi (bascule).
    accroupi: bool,
    /// (v491) Le micro ouvert, le zoom mis, la liste des joueurs montrée (bascules).
    micro: bool,
    zoom: bool,
    joueurs: bool,
    /// (v491) Le menu « … » est ouvert.
    plus: bool,
    /// (v495) Le doigt posé sur une ligne du menu « … », et laquelle : elle agit au doigt levé
    /// sur elle (la règle des boutons du jeu).
    ligne: Option<(u64, Ligne)>,
    /// Un doigt a déjà touché l'écran : les commandes se dessinent.
    vu: bool,
}

impl Tactile {
    /// Les commandes sont-elles à dessiner ? (Dès qu'un doigt a touché l'écran.)
    pub fn visible(&self) -> bool {
        self.vu
    }

    /// Essais (`MINELIB_TACTILE`) : les commandes se dessinent sans qu'un doigt ait touché.
    pub fn montre(&mut self) {
        self.vu = true;
    }

    /// Essais (`MINELIB_TACTILE=plus`) : le menu « … » ouvert.
    pub fn montre_plus(&mut self) {
        self.vu = true;
        self.plus = true;
    }

    /// Un doigt est-il posé (joystick, vue, bouton) ?
    pub fn tenu(&self) -> bool {
        self.manche.is_some() || self.pouce.is_some() || !self.tenus.is_empty()
    }

    /// Le joueur joue autrement (clavier, souris, manette) : les commandes ne se dessinent
    /// plus, jusqu'au prochain doigt posé ; les bascules tombent.
    pub fn cache(&mut self) {
        self.vu = false;
        self.accroupi = false;
        self.micro = false;
        self.zoom = false;
        self.joueurs = false;
        self.plus = false;
        self.ligne = None;
    }

    /// Plus aucun doigt ne commande (un menu s'ouvre, la partie est quittée) ; les bascules
    /// « accroupi » et « micro » sont gardées, le menu « … » se referme.
    pub fn lache(&mut self) {
        self.manche = None;
        self.pouce = None;
        self.tenus.clear();
        self.plus = false;
        self.ligne = None;
        self.zoom = false;
        self.joueurs = false;
    }

    /// Les doigts de cette image (`doigts` : dans l'ordre où ils sont arrivés) deviennent ce
    /// que le jeu doit faire. (v518) Gaucher : calculé dans le miroir (`Cadre::miroir`), les
    /// doigts retournés, et ce qui en sort remis à l'endroit (la marche et la vue de côté
    /// changent de sens, les endroits touchés reviennent sur l'écran).
    pub fn image(&mut self, doigts: &[Finger], c: &Cadre, dt: f32) -> Sortie {
        if !c.gaucher {
            return self.image_droitier(doigts, c, dt);
        }
        let w = c.size.0;
        let retourne = |p: (f32, f32)| (w - p.0, p.1);
        let doigts: Vec<Finger> = doigts
            .iter()
            .map(|d| Finger {
                pos: retourne(d.pos),
                ..*d
            })
            .collect();
        let mut s = self.image_droitier(&doigts, &c.miroir(), dt);
        s.marche.0 = -s.marche.0;
        s.vue.0 = -s.vue.0;
        s.vue_deg.0 = -s.vue_deg.0;
        s.tape = s.tape.map(retourne);
        s.appui = s.appui.map(retourne);
        for p in &mut s.departs {
            *p = retourne(*p);
        }
        s
    }

    fn image_droitier(&mut self, doigts: &[Finger], c: &Cadre, dt: f32) -> Sortie {
        let mut s = Sortie::default();
        let boutons = boutons(c);
        let tape_px = TAPE_DP * c.dp;
        for d in doigts {
            match d.phase {
                FingerPhase::Down => {
                    self.vu = true;
                    // Le menu « … » ouvert prend le doigt : une ligne touchée fait son action,
                    // un doigt ailleurs le referme (sans rien faire d'autre). (v495) La règle des
                    // boutons du jeu : l'action d'une ligne part au doigt levé sur elle (plus bas).
                    if self.plus {
                        match ligne_sous(c, d.pos) {
                            Some(l) if self.ligne.is_none() => self.ligne = Some((d.id, l)),
                            Some(_) => {}
                            None => {
                                self.plus = false;
                                self.ligne = None;
                            }
                        }
                        continue;
                    }
                    if let Some(b) = bouton_sous(&boutons, d.pos, c.dp) {
                        self.tenus.retain(|t| t.0 != d.id);
                        self.tenus.push((d.id, b, d.pos));
                        match b {
                            Bouton::Saut => s.saut_presse = true,
                            // (v526) Les deux à la fois.
                            Bouton::SautAccroupi => {
                                s.saut_presse = true;
                                s.accroupi_presse = true;
                            }
                            Bouton::Accroupi => {
                                if !c.vol {
                                    self.accroupi = !self.accroupi;
                                }
                                s.accroupi_presse = c.vol || self.accroupi;
                            }
                            // Les commandes du jeu (tirer, viser, recharger, changer d'arme,
                            // utiliser, signaler) partent au doigt posé, comme leur touche.
                            Bouton::Tir => s.pressees.push(Action::FpsFire),
                            Bouton::Lunette => s.pressees.push(Action::FpsScope),
                            Bouton::Recharge => s.pressees.push(Action::FpsReload),
                            Bouton::Arme => s.pressees.push(Action::FpsLastWeapon),
                            Bouton::Utiliser => s.pressees.push(Action::FpsUse),
                            Bouton::Ping => s.pressees.push(Action::FpsPing),
                            Bouton::Scores => {}
                            // (v495) Les boutons d'action (pause, tchat, infos, caméra, sac,
                            // achat, « … », micro, oui, non) : au doigt levé, sur eux (la règle
                            // des boutons du jeu, plus bas).
                            _ => {}
                        }
                    } else if let Some(z) = c.zones.iter().find(|z| dans_rect(z.rect, d.pos)) {
                        s.pressees.push(z.action);
                    } else if let Some(i) = case_sous(c, d.pos) {
                        s.case = Some(i);
                    } else if d.pos.0 < c.size.0 / 2.0 {
                        if self.manche.is_none() {
                            self.manche = Some((d.id, d.pos, d.pos));
                            s.departs.push(d.pos);
                        }
                    } else if self.pouce.is_none() {
                        s.departs.push(d.pos);
                        self.pouce = Some(Pouce {
                            id: d.id,
                            depart: d.pos,
                            pos: d.pos,
                            age: 0.0,
                            etat: Etat::Indecis,
                        });
                    }
                }
                FingerPhase::Move => {
                    if let Some(m) = &mut self.manche {
                        if m.0 == d.id {
                            m.2 = d.pos;
                        }
                    }
                    // Un doigt posé sur « tirer » ou la lunette vise en glissant. (v513) À la
                    // vitesse de la vue au doigt.
                    if let Some(t) = self.tenus.iter_mut().find(|t| t.0 == d.id) {
                        if matches!(t.1, Bouton::Tir | Bouton::Lunette) {
                            s.vue.0 += (d.pos.0 - t.2 .0) * c.vue_vitesse;
                            s.vue.1 += (d.pos.1 - t.2 .1) * c.vue_vitesse;
                        }
                        t.2 = d.pos;
                    }
                    if let Some(p) = &mut self.pouce {
                        if p.id == d.id {
                            p.pos = d.pos;
                            if p.etat == Etat::Indecis {
                                let (dx, dy) = (d.pos.0 - p.depart.0, d.pos.1 - p.depart.1);
                                if dx.hypot(dy) > tape_px {
                                    p.etat = Etat::Regarde;
                                }
                            }
                        }
                    }
                }
                FingerPhase::Up | FingerPhase::Cancel => {
                    // (v495) RÈGLE DES BOUTONS DU JEU (`claude/regles-des-boutons.md`) : un
                    // bouton qui fait une action (pause, tchat, infos, caméra, sac, achat) ne la
                    // fait qu'au doigt levé, posé sur lui et levé sur lui ; sauter et
                    // s'accroupir se tiennent, ils partent au doigt posé.
                    let sous = bouton_sous(&boutons, d.pos, c.dp);
                    if let Some(&(_, b, _)) = self.tenus.iter().find(|t| t.0 == d.id) {
                        if d.phase == FingerPhase::Up && au_relacher(b) && sous == Some(b) {
                            match b {
                                Bouton::Oui => s.pressees.push(Action::FpsVoteYes),
                                Bouton::Non => s.pressees.push(Action::FpsVoteNo),
                                Bouton::Micro => self.micro = !self.micro,
                                Bouton::Plus => self.plus = true,
                                autre => s.boutons.push(autre),
                            }
                        }
                    }
                    // (v495) Une ligne du menu « … » : son action au doigt levé sur elle ; le
                    // menu se referme (levé ailleurs : rien d'autre).
                    if let Some((id, l)) = self.ligne {
                        if id == d.id {
                            if d.phase == FingerPhase::Up && ligne_sous(c, d.pos) == Some(l) {
                                match l {
                                    Ligne::Une(a) => s.pressees.push(a),
                                    Ligne::Zoom => self.zoom = !self.zoom,
                                    Ligne::Joueurs => self.joueurs = !self.joueurs,
                                }
                            }
                            self.ligne = None;
                            self.plus = false;
                        }
                    }
                    self.tenus.retain(|t| t.0 != d.id);
                    if self.manche.is_some_and(|m| m.0 == d.id) {
                        self.manche = None;
                    }
                    if let Some(p) = self.pouce {
                        if p.id == d.id {
                            // (En FPS, une tape dans le monde ne fait rien : on tire au bouton.)
                            if d.phase == FingerPhase::Up
                                && p.etat == Etat::Indecis
                                && p.age <= TAPE_S
                                && !c.fps
                            {
                                s.tape = Some(p.depart);
                            }
                            self.pouce = None;
                        }
                    }
                }
            }
        }
        // (v513) « Le problème principal, c'est que le joystick de droite bouge » (Viendax,
        // 12 décembre, 23 h) : c'est un vrai joystick. Sa base reste là où le pouce s'est posé ;
        // poussé, la vue tourne tant qu'il l'est, d'autant plus vite qu'il est poussé loin
        // (comme le stick droit d'une manette, avec la même courbe : de petits gestes visent
        // finement), jusqu'à `VUE_DEG_S` × la vitesse réglée, à fond. Avant, il suivait le
        // pouce, et la vue ne tournait que du glissé.
        if let Some(p) = self.pouce.filter(|p| p.etat == Etat::Regarde) {
            let r = MANCHE_DP * c.dp;
            let (dx, dy) = (p.pos.0 - p.depart.0, p.pos.1 - p.depart.1);
            let l = dx.hypot(dy);
            let v = (l / r.max(1.0)).min(1.0);
            if v > VUE_MORT && l > 0.0 {
                let k = (v - VUE_MORT) / (1.0 - VUE_MORT);
                let k = k * k.sqrt();
                let vit = c.vue_vitesse.max(0.0);
                s.vue_deg.0 += dx / l * k * VUE_DEG_S.0 * vit * dt;
                s.vue_deg.1 += dy / l * k * VUE_DEG_S.1 * vit * dt;
            }
        }
        // Le temps passe pour le pouce posé : resté sans glisser, il appuie (construction) ; en
        // FPS, il regarde (un doigt qui se pose pour viser ne tire pas).
        if let Some(p) = &mut self.pouce {
            p.age += dt;
            if p.etat == Etat::Indecis && p.age >= APPUI_S {
                if c.fps {
                    p.etat = Etat::Regarde;
                } else {
                    p.etat = Etat::Appuie;
                    s.appui_debut = true;
                }
            }
            if p.etat == Etat::Appuie {
                s.appui = Some(p.pos);
            }
        }
        if let Some((_, o, p)) = self.manche {
            let r = MANCHE_DP * c.dp;
            let (dx, dy) = (p.0 - o.0, p.1 - o.1);
            s.marche = manche(dx, dy, r);
            let l = dx.hypot(dy);
            if c.fps {
                // À peine poussé : on marche sans bruit.
                if l >= r * MANCHE_MORT && l < r * MARCHE_LENTE {
                    s.tenues.push(Action::FpsWalk);
                }
            } else if l > r * COURSE && -dy > l * 0.7 {
                // Poussé loin, vers l'avant : on court.
                s.tenues.push(Action::Sprint);
            }
        }
        let tenu = |b: Bouton| self.tenus.iter().any(|t| t.1 == b);
        // (v526) Le rond entre les deux : sauter et s'accroupir tant qu'il est tenu.
        let les_deux = tenu(Bouton::SautAccroupi);
        s.saut = tenu(Bouton::Saut) || les_deux || s.saut_presse;
        // À terre, la bascule ; en vol, le bouton tenu (descendre), et la bascule tombe.
        if c.vol {
            self.accroupi = false;
            s.accroupi = tenu(Bouton::Accroupi) || les_deux;
        } else {
            s.accroupi = self.accroupi || les_deux;
        }
        if tenu(Bouton::Tir) || s.pressees.contains(&Action::FpsFire) {
            s.tenues.push(Action::FpsFire);
        }
        if tenu(Bouton::Lunette) {
            s.tenues.push(Action::FpsScope);
        }
        if tenu(Bouton::Utiliser) {
            s.tenues.push(Action::FpsUse);
        }
        if self.micro {
            s.tenues.push(if c.fps {
                Action::FpsVoice
            } else {
                Action::Talk
            });
        }
        if self.zoom && !c.fps {
            s.tenues.push(Action::Zoom);
        }
        s.tab = tenu(Bouton::Scores) || (self.joueurs && !c.fps);
        s
    }

    /// Les entrées du jeu pour cette image : celles de `input` (clavier, souris, manette),
    /// plus ce que demandent les doigts, par les touches réglées dans les commandes. (Les
    /// actions sans touche réglée passent par `Sortie::actions` et `Bindings::set_direct`.)
    /// (v513) `degres_par_point` : ce que vaut un point de souris, en degrés (le joystick de
    /// droite passe par le chemin de la souris, comme la manette : la lunette le ralentit pareil).
    pub fn entrees(
        s: &Sortie,
        input: &Input,
        keys: &Bindings,
        fps: bool,
        degres_par_point: f32,
    ) -> Input {
        let mut i = input.clone();
        let (tenues, pressees) = s.actions(fps);
        for a in tenues {
            press(&mut i, keys, a, false);
        }
        for a in pressees {
            press(&mut i, keys, a, true);
        }
        if s.boutons.contains(&Bouton::Pause) {
            i.hold(KeyCode::Escape, true);
        }
        if s.tab {
            i.hold(KeyCode::Tab, false);
        }
        i.mouse_delta.0 += s.vue.0 as f64;
        i.mouse_delta.1 += s.vue.1 as f64;
        let k = degres_par_point.max(1e-6);
        i.mouse_delta.0 += f64::from(s.vue_deg.0 / k);
        i.mouse_delta.1 += f64::from(s.vue_deg.1 / k);
        i
    }

    /// Dessine les commandes : les deux joysticks (là où sont les pouces, ou à leur place de
    /// repos), les boutons, et le menu « … » s'il est ouvert. Transparents : le jeu se voit à
    /// travers.
    pub fn dessine(&self, ui: &mut Ui, c: &Cadre) {
        // (v518) Gaucher : dessiné comme pour un droitier dans le miroir, puis retourné.
        if c.gaucher {
            let debut = ui.len();
            self.dessine_droitier(ui, &c.miroir());
            ui.mirror_since(debut, c.size.0);
        } else {
            self.dessine_droitier(ui, c);
        }
    }

    fn dessine_droitier(&self, ui: &mut Ui, c: &Cadre) {
        if !self.vu {
            return;
        }
        let dp = c.dp;
        if c.discret {
            // L'interface est masquée : seulement le bouton « … », à peine visible (et son
            // menu, s'il est ouvert).
            if let Some((b, centre, rayon)) = boutons(c).into_iter().find(|b| b.0 == Bouton::Plus) {
                anneau(ui, centre, rayon, 2.0 * dp, [1.0, 1.0, 1.0, 0.14]);
                icone(ui, b, centre, rayon, [1.0, 1.0, 1.0, 0.22], dp);
            }
            self.dessine_menu(ui, c);
            return;
        }
        let r = MANCHE_DP * dp;
        let (x0, y1) = (c.bords[0], c.size.1 - c.bords[3]);
        // Le joystick de gauche : sous le pouce, sinon à sa place de repos.
        let repos = (
            x0 + (ECART_DP + 40.0) * dp + r,
            y1 - (ECART_DP + 16.0) * dp - r,
        );
        let (centre, bout, a) = match self.manche {
            Some((_, o, p)) => {
                let (dx, dy) = (p.0 - o.0, p.1 - o.1);
                let l = dx.hypot(dy).max(1e-3);
                let k = (r / l).min(1.0);
                (o, (o.0 + dx * k, o.1 + dy * k), 1.0)
            }
            None => (repos, repos, 0.55),
        };
        anneau(ui, centre, r, 2.5 * dp, [1.0, 1.0, 1.0, 0.30 * a]);
        disque(ui, centre, r, [0.0, 0.0, 0.0, 0.12 * a]);
        disque(ui, bout, 24.0 * dp, [1.0, 1.0, 1.0, 0.32 * a]);
        // Celui de droite, le même en plus discret : (v513) sa base là où le pouce qui regarde
        // s'est posé, son bouton sous le pouce (plus vif quand il appuie pour casser) ; au
        // repos, à sa place, entre le milieu de l'écran et les boutons, à la hauteur de celui
        // de gauche (en FPS, plus haut et plus au milieu : les boutons de tir sont en bas à
        // droite).
        let repos_droit = if c.fps {
            (c.size.0 * 0.6, repos.1 - 80.0 * dp)
        } else {
            (c.size.0 * 0.66, repos.1)
        };
        match self.pouce {
            // (v513) Sa base reste là où le pouce s'est posé ; le bouton suit le pouce, dans
            // l'anneau.
            Some(p) => {
                let vif = if p.etat == Etat::Appuie { 0.55 } else { 0.34 };
                let (dx, dy) = (p.pos.0 - p.depart.0, p.pos.1 - p.depart.1);
                let k = (r / dx.hypot(dy).max(1e-3)).min(1.0);
                let bout = (p.depart.0 + dx * k, p.depart.1 + dy * k);
                anneau(ui, p.depart, r, 2.5 * dp, [1.0, 1.0, 1.0, vif]);
                disque(ui, bout, 24.0 * dp, [1.0, 1.0, 1.0, vif * 0.7]);
            }
            None => {
                anneau(ui, repos_droit, r, 2.5 * dp, [1.0, 1.0, 1.0, 0.16]);
                disque(ui, repos_droit, 24.0 * dp, [1.0, 1.0, 1.0, 0.14]);
            }
        }
        let tous = boutons(c);
        // (v526) Le rond des deux à la fois d'abord, derrière les deux autres.
        self.dessine_les_deux(ui, c, &tous);
        for (b, (cx, cy), rayon) in tous {
            if b == Bouton::SautAccroupi {
                continue;
            }
            let tenu = self.tenus.iter().any(|t| t.1 == b)
                || (b == Bouton::Accroupi && self.accroupi && !c.vol)
                || (b == Bouton::Micro && self.micro)
                || (b == Bouton::Plus && self.plus)
                || (b == Bouton::Utiliser && c.utiliser);
            let a = if tenu { 1.7 } else { 1.0 };
            let teinte = match b {
                Bouton::Oui => [0.35, 1.0, 0.45],
                Bouton::Non => [1.0, 0.4, 0.35],
                Bouton::Micro if self.micro => [0.45, 1.0, 0.5],
                Bouton::Utiliser if c.utiliser => [1.0, 0.85, 0.35],
                Bouton::Tele => [1.0, 0.85, 0.35],
                _ => [1.0, 1.0, 1.0],
            };
            disque(ui, (cx, cy), rayon, [0.0, 0.0, 0.0, 0.22 * a]);
            anneau(
                ui,
                (cx, cy),
                rayon,
                2.0 * dp,
                [teinte[0], teinte[1], teinte[2], 0.30 * a],
            );
            icone(
                ui,
                b,
                (cx, cy),
                rayon,
                [teinte[0], teinte[1], teinte[2], (0.62 * a).min(1.0)],
                dp,
            );
        }
        self.dessine_menu(ui, c);
    }

    /// (v526) Le rond de « sauter et s'accroupir à la fois », derrière les deux : rien ne s'en
    /// dessine sous eux (ils sont transparents : il ne s'y verrait pas moins), une bordure moitié
    /// moins épaisse que la leur, et un « + ». (v528) « Le + finalement mets-le en haut à gauche
    /// du rond » (Viendax, 13 décembre) : le plus en haut à gauche possible, là où il se voit en
    /// entier (`place_du_plus`).
    fn dessine_les_deux(&self, ui: &mut Ui, c: &Cadre, tous: &[(Bouton, (f32, f32), f32)]) {
        let Some(&(_, m, r)) = tous.iter().find(|b| b.0 == Bouton::SautAccroupi) else {
            return;
        };
        let devant: Vec<((f32, f32), f32)> = tous
            .iter()
            .filter(|b| matches!(b.0, Bouton::Saut | Bouton::Accroupi))
            .map(|b| (b.1, b.2))
            .collect();
        let dp = c.dp;
        let a = if self.tenus.iter().any(|t| t.1 == Bouton::SautAccroupi) {
            1.7
        } else {
            1.0
        };
        disque_hors(ui, m, r, [0.0, 0.0, 0.0, 0.22 * a], &devant);
        anneau_hors(ui, m, r, 1.0 * dp, [1.0, 1.0, 1.0, 0.30 * a], &devant);
        let centre = place_du_plus(m, r, &devant, dp);
        icone(
            ui,
            Bouton::SautAccroupi,
            centre,
            r * PLUS_PART,
            [1.0, 1.0, 1.0, (0.62 * a).min(1.0)],
            dp,
        );
    }

    /// (v491) Le menu « … », s'il est ouvert : ses lignes, celles qui sont en service marquées
    /// de vert.
    fn dessine_menu(&self, ui: &mut Ui, c: &Cadre) {
        if !self.plus {
            return;
        }
        let dp = c.dp;
        let echelle = (dp * 1.2).floor().max(1.0);
        for (ligne, [x, y, l, h]) in lignes(c) {
            let actif = (ligne == Ligne::Zoom && self.zoom)
                || (ligne == Ligne::Joueurs && self.joueurs)
                || (ligne == Ligne::Une(Action::HideHud) && c.discret);
            ui.rect(
                x,
                y,
                l,
                h,
                [0.05, 0.05, 0.07, if actif { 0.95 } else { 0.88 }],
            );
            if actif {
                ui.rect(x, y, 3.0 * dp, h, [0.45, 1.0, 0.5, 0.9]);
            }
            ui.text(
                x + 12.0 * dp,
                y + (h - 8.0 * echelle) / 2.0,
                echelle,
                [1.0, 1.0, 1.0, 0.95],
                nom(ligne),
            );
        }
    }
}

impl Sortie {
    /// (v491) Toutes les actions que les doigts tiennent, et pressent, à cette image (en
    /// construction, ou en FPS) : pour les touches réglées (`Tactile::entrees`) et, sans
    /// touche, pour `Bindings::set_direct`.
    pub fn actions(&self, fps: bool) -> (Vec<Action>, Vec<Action>) {
        let (avant, arriere, gauche, droite, saut, bas) = if fps {
            (
                Action::FpsForward,
                Action::FpsBack,
                Action::FpsLeft,
                Action::FpsRight,
                Action::FpsJump,
                Action::FpsDuck,
            )
        } else {
            (
                Action::Forward,
                Action::Back,
                Action::Left,
                Action::Right,
                Action::Jump,
                Action::Sneak,
            )
        };
        let mut tenues = self.tenues.clone();
        let mut pressees = self.pressees.clone();
        // Le joystick : chaque côté poussé de plus de 38 % tient sa touche (huit directions).
        let (x, y) = self.marche;
        for (a, v) in [(avant, y), (arriere, -y), (droite, x), (gauche, -x)] {
            if v > 0.38 {
                tenues.push(a);
            }
        }
        if self.saut {
            tenues.push(saut);
        }
        if self.saut_presse {
            pressees.push(saut);
        }
        if self.accroupi {
            tenues.push(bas);
        }
        if self.accroupi_presse {
            pressees.push(bas);
        }
        // Construction : l'appui casse, la tape pose ou utilise.
        if self.appui.is_some() {
            tenues.push(Action::Attack);
            if self.appui_debut {
                pressees.push(Action::Attack);
            }
        }
        if self.tape.is_some() {
            pressees.push(Action::Use);
        }
        for b in &self.boutons {
            let a = match b {
                Bouton::Tchat if fps => Action::FpsChat,
                Bouton::Tchat => Action::Chat,
                Bouton::Infos => Action::Debug,
                Bouton::Camera => Action::Perspective,
                Bouton::Achat => Action::FpsBuy,
                Bouton::Sac => Action::Inventory,
                _ => continue,
            };
            pressees.push(a);
        }
        (tenues, pressees)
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

/// Le joystick poussé de (`dx`, `dy`) pixels depuis son centre, de rayon `r` : à droite et en
/// avant, de −1 à 1 ; rien près du centre.
pub fn manche(dx: f32, dy: f32, r: f32) -> (f32, f32) {
    let l = dx.hypot(dy);
    if r <= 0.0 || l < r * MANCHE_MORT {
        return (0.0, 0.0);
    }
    let k = (l / r).min(1.0) / l;
    // (L'écran descend : pousser vers le haut, c'est avancer.)
    (dx * k, -dy * k)
}

/// Les boutons de ce cadre : lequel, son centre, son rayon (pixels). Dans les bords sûrs ;
/// seulement ceux qui servent (caméra et sac en construction ; tir, lunette, recharge, arme,
/// utiliser, scores et ping en FPS ; achat quand on peut acheter ; oui et non pendant un vote).
pub fn boutons(c: &Cadre) -> Vec<(Bouton, (f32, f32), f32)> {
    disposition(c, taille_qui_tient(c))
}

/// (v518) Les boutons à la taille `t` (voir `boutons`).
fn disposition(c: &Cadre, t: f32) -> Vec<(Bouton, (f32, f32), f32)> {
    let dp = c.dp;
    // (v518) La taille des boutons réglée : ceux du jeu (sous le pouce droit). Les écarts, et
    // les petits boutons des menus en haut (pause, tchat…), restent à leur taille.
    let db = dp * t;
    let (gros, moyen, petit, ecart) = (GROS_DP * db, MOYEN_DP * db, PETIT_DP * db, ECART_DP * dp);
    let x0 = c.bords[0] + ecart;
    let x1 = c.size.0 - c.bords[2] - ecart;
    let y0 = c.bords[1] + ecart;
    let y1 = c.size.1 - c.bords[3] - ecart;
    // Le coin des boutons du haut, et la place libre de sa première rangée (à gauche de
    // « infos ») : le bouton d'achat ou celui de la télé y passe quand, grossis, ils ne tiennent
    // plus au-dessus de « sauter » (un écran bas).
    let haut = PETIT_DP * dp;
    let pas = 2.0 * haut + ecart;
    let bas_du_coin = y0 + 2.0 * pas - ecart;
    let case_libre = (x1 - haut - 3.0 * pas, y0 + haut);
    let au_dessus = |saut: (f32, f32), r: f32| {
        let p = (saut.0, saut.1 - gros - ecart - r);
        if p.1 - r >= bas_du_coin + ecart || t <= 1.0 {
            (p, r)
        } else {
            (case_libre, haut)
        }
    };
    let mut v = Vec::with_capacity(17);
    // (v526) Les centres de « sauter » et de « s'accroupir », pour le rond des deux à la fois.
    let deux: ((f32, f32), (f32, f32));
    if c.fps {
        // En bas à droite, sous le pouce droit, au-dessus des munitions (écrites dans ce coin) :
        // s'accroupir au coin, sauter au-dessus ; tirer à leur gauche, la lunette au-dessus de
        // tirer ; recharger et changer d'arme en bas, plus à gauche.
        let yb = y1 - 34.0 * dp;
        let bas = (x1 - gros, yb - gros);
        let saut = (bas.0, bas.1 - 2.0 * gros - ecart - ECART_DEUX_DP * dp);
        let tir = TIR_DP * db;
        let feu = (bas.0 - gros - 14.0 * dp - tir, yb - 44.0 * dp);
        v.push((Bouton::Accroupi, bas, gros));
        v.push((Bouton::Saut, saut, gros));
        deux = (saut, bas);
        v.push((Bouton::Tir, feu, tir));
        v.push((
            Bouton::Lunette,
            (feu.0 - 14.0 * dp, feu.1 - tir - ecart - moyen),
            moyen,
        ));
        let recharge = (feu.0 - tir - ecart - petit, yb - petit - 2.0 * dp);
        v.push((Bouton::Recharge, recharge, petit));
        v.push((
            Bouton::Arme,
            (recharge.0 - 2.0 * petit - ecart, recharge.1),
            petit,
        ));
        // « Utiliser » (la main) : au-dessus de recharger, à gauche de la lunette.
        v.push((
            Bouton::Utiliser,
            (recharge.0 - 2.0 * dp, recharge.1 - 2.0 * petit - ecart),
            petit,
        ));
        if c.achat {
            let (p, r) = au_dessus(saut, moyen);
            v.push((Bouton::Achat, p, r));
        }
        if let Some(y) = c.vote {
            // (v518) Dans le miroir d'un gaucher : à droite, oui à droite de non (retournés,
            // ils reviennent sous le panneau du vote, oui à gauche).
            if c.miroir {
                let oui = (x1 - moyen, y + ecart + moyen);
                v.push((Bouton::Oui, oui, moyen));
                v.push((Bouton::Non, (oui.0 - 2.0 * moyen - ecart, oui.1), moyen));
            } else {
                let oui = (x0 + moyen, y + ecart + moyen);
                v.push((Bouton::Oui, oui, moyen));
                v.push((Bouton::Non, (oui.0 + 2.0 * moyen + ecart, oui.1), moyen));
            }
        }
    } else {
        // En bas à droite, sous le pouce droit : sauter au coin, s'accroupir à sa gauche, un
        // peu plus bas (l'arc que fait le pouce).
        let saut = (x1 - gros, y1 - gros - 34.0 * dp);
        let bas = (saut.0 - 2.0 * gros - ecart - ECART_DEUX_DP * dp, y1 - gros);
        v.push((Bouton::Saut, saut, gros));
        v.push((Bouton::Accroupi, bas, gros));
        deux = (saut, bas);
        // (v492) La télé devant soi en plein écran : au-dessus de sauter.
        if c.tele {
            let (p, r) = au_dessus(saut, moyen);
            v.push((Bouton::Tele, p, r));
        }
    }
    // En haut à droite, deux rangées, de droite à gauche (le milieu du haut de l'écran reste
    // au jeu : le score du FPS, le message du haut) : pause, tchat, infos ; dessous : le
    // micro, le menu « … », puis les deux du mode.
    let (a, b) = if c.fps {
        (Bouton::Scores, Bouton::Ping)
    } else {
        (Bouton::Sac, Bouton::Camera)
    };
    for (rang, rangee) in [
        &[Bouton::Pause, Bouton::Tchat, Bouton::Infos][..],
        &[Bouton::Micro, Bouton::Plus, a, b][..],
    ]
    .into_iter()
    .enumerate()
    {
        for (i, q) in rangee.iter().enumerate() {
            v.push((
                *q,
                (x1 - haut - i as f32 * pas, y0 + haut + rang as f32 * pas),
                haut,
            ));
        }
    }
    // (v526) Le rond des deux à la fois : au milieu de « sauter » et de « s'accroupir », un peu
    // plus petit qu'eux, derrière eux (`dessine_droitier`) ; le dernier de la liste, pour qu'un
    // doigt sur l'un des deux reste à celui-là (`bouton_sous` prend le premier qui convient).
    let (a, b) = deux;
    let milieu = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    v.push((Bouton::SautAccroupi, milieu, gros * LES_DEUX_PART));
    v
}

/// (v491) La place prise en haut à droite par les deux rangées de petits boutons (x, y,
/// largeur, hauteur, en pixels) : le jeu range son interface à côté (le fil des éliminations
/// du FPS).
pub fn coin_des_boutons(c: &Cadre) -> [f32; 4] {
    let (petit, ecart) = (PETIT_DP * c.dp, ECART_DP * c.dp);
    let pas = 2.0 * petit + ecart;
    let (l, h) = (4.0 * pas - ecart, 2.0 * pas - ecart);
    let x = c.size.0 - c.bords[2] - ecart - l;
    // (v518) Gaucher : en haut à gauche.
    let x = if c.gaucher { c.size.0 - x - l } else { x };
    [x, c.bords[1] + ecart, l, h]
}

/// (v518) La taille des boutons du cadre (Commandes → Tactile), bornée.
fn taille(c: &Cadre) -> f32 {
    if c.taille.is_finite() {
        c.taille.clamp(0.75, 1.5)
    } else {
        1.0
    }
}

/// (v518) La taille réglée, réduite par pas de 0,05 tant que des boutons qui ne se touchaient
/// pas se touchent, sortent de l'écran (un écran très bas : « sauter » monterait jusqu'aux
/// boutons du haut) ou passent dans la moitié de l'écran du pouce de marche (un écran étroit).
/// Jamais sous 1 (la taille de base ne bouge pas), ni sous la taille réglée.
/// Calculée avec tous les boutons qui peuvent venir (le bouton d'achat, celui de la télé) : la
/// taille ne change pas quand l'un d'eux apparaît.
fn taille_qui_tient(c: &Cadre) -> f32 {
    let voulue = taille(c);
    let plancher = voulue.min(1.0);
    if voulue <= plancher {
        return voulue;
    }
    let mut essai = if c.gaucher { c.miroir() } else { c.clone() };
    essai.achat = true;
    essai.tele = true;
    essai.vote = None;
    let (l, h) = essai.size;
    let (b0, b1, b2, b3) = (
        essai.bords[0],
        essai.bords[1],
        essai.bords[2],
        essai.bords[3],
    );
    let touche = |v: &[(Bouton, (f32, f32), f32)], i: usize, j: usize| {
        let ((xa, ya), ra) = (v[i].1, v[i].2);
        let ((xb, yb), rb) = (v[j].1, v[j].2);
        (xa - xb).hypot(ya - yb) < ra + rb
    };
    let base = disposition(&essai, plancher);
    // La moitié gauche de l'écran reste au pouce de marche (et au tchat) : les boutons du jeu
    // ne la prennent pas (s'ils ne la prenaient pas déjà).
    let a_droite = |v: &[(Bouton, (f32, f32), f32)]| {
        v.iter()
            .filter(|(q, ..)| !matches!(q, Bouton::Oui | Bouton::Non))
            .all(|(_, (x, _), r)| x - r >= l / 2.0)
    };
    let moitie = a_droite(&base);
    let mut t = voulue;
    while t > plancher + 1e-4 {
        let v = disposition(&essai, t);
        let dedans = v
            .iter()
            .all(|(_, (x, y), r)| x - r >= b0 && x + r <= l - b2 && y - r >= b1 && y + r <= h - b3)
            && (!moitie || a_droite(&v));
        let separes = v.len() == base.len()
            && (0..v.len())
                .all(|i| (i + 1..v.len()).all(|j| touche(&base, i, j) || !touche(&v, i, j)));
        if dedans && separes {
            return t;
        }
        t -= 0.05;
    }
    plancher
}

/// (v491) Le dessin d'un bouton, en petit, pour une aide écrite (« [la main] Ramasser… ») :
/// centré en `centre`, de rayon `r` pixels.
pub fn pictogramme(ui: &mut Ui, b: Bouton, centre: (f32, f32), r: f32, couleur: [f32; 4]) {
    icone(ui, b, centre, r, couleur, r / PETIT_DP);
}

/// (v491) Les lignes du menu « … » : les actions rares du mode, sous les deux rangées du
/// haut, à droite ; en colonnes, de droite à gauche, quand une seule ne tient pas dans la
/// hauteur de l'écran.
fn lignes(c: &Cadre) -> Vec<(Ligne, [f32; 4])> {
    let dp = c.dp;
    let (l, h, e) = (LIGNE_L_DP * dp, LIGNE_H_DP * dp, LIGNE_ECART_DP * dp);
    let coin = coin_des_boutons(c);
    let y0 = coin[1] + coin[3] + ECART_DP * dp;
    let x1 = c.size.0 - c.bords[2] - ECART_DP * dp;
    let quoi: &[Ligne] = if c.fps {
        &[
            Ligne::Une(Action::FpsDrop),
            Ligne::Une(Action::FpsRebuy),
            Ligne::Une(Action::FpsTeamChat),
            Ligne::Une(Action::FpsScreenshot),
        ]
    } else {
        &[
            Ligne::Une(Action::Pick),
            Ligne::Une(Action::Drop),
            Ligne::Zoom,
            Ligne::Joueurs,
            Ligne::Une(Action::LightEditor),
            Ligne::Une(Action::HideHud),
            Ligne::Une(Action::Screenshot),
        ]
    };
    let haut = c.size.1 - c.bords[3] - ECART_DP * dp - y0;
    let par_colonne = (((haut + e) / (h + e)).floor() as usize).max(1);
    quoi.iter()
        .enumerate()
        .map(|(i, q)| {
            let (col, rang) = (i / par_colonne, i % par_colonne);
            let x = x1 - l - col as f32 * (l + e);
            (*q, [x, y0 + rang as f32 * (h + e), l, h])
        })
        .collect()
}

/// (v499) Ce que fait chaque geste et chaque bouton, pour les réglages des commandes (qui, ce
/// qu'il fait), en construction ou en FPS.
pub fn commandes(fps: bool) -> &'static [(&'static str, &'static str)] {
    if fps {
        &[
            ("Pouce gauche", "Se déplacer (à peine poussé : marcher)"),
            (
                "Pouce droit",
                "Viser : le pousser (plus loin, plus vite)",
            ),
            ("Bouton tirer", "Tirer (glisser dessus : viser en tirant)"),
            ("Près du tir", "Lunette, recharger, changer d'arme"),
            ("La main", "Utiliser, ramasser, désamorcer"),
            ("Barre des armes", "Toucher une arme pour la prendre"),
            ("Boutons du bas", "Sauter, s'accroupir"),
            (
                "En haut à droite",
                "Pause, tchat, infos, micro, scores, ping",
            ),
            (
                "Bouton « … »",
                "Lâcher l'arme, racheter, tchat d'équipe",
            ),
            ("Bouton d'achat", "Quand on peut acheter"),
        ]
    } else {
        &[
            ("Pouce gauche", "Se déplacer (poussé loin : courir)"),
            (
                "Pouce droit",
                "Regarder : le pousser (plus loin, plus vite)",
            ),
            ("Une tape", "Poser, utiliser là où l'on touche"),
            ("Rester appuyé", "Casser le bloc touché, puis le suivant"),
            ("Bouton sauter", "Sauter (deux tapes : voler)"),
            ("Bouton accroupi", "S'accroupir (en vol : descendre)"),
            ("Barre d'objets", "Toucher une case pour la prendre"),
            (
                "En haut à droite",
                "Pause, tchat, infos, micro, sac, caméra",
            ),
            (
                "Bouton « … »",
                "Prendre le bloc, lâcher, zoom, joueurs",
            ),
            ("Devant une télé", "Bouton plein écran"),
        ]
    }
}

/// (v518) Le nom d'une ligne de `commandes` pour un gaucher : la gauche et la droite échangées
/// (les commandes sont retournées, voir `Cadre::gaucher`).
pub fn du_bon_cote(qui: &'static str, gaucher: bool) -> &'static str {
    if !gaucher {
        return qui;
    }
    match qui {
        "Pouce gauche" => "Pouce droit",
        "Pouce droit" => "Pouce gauche",
        "En haut à droite" => "En haut à gauche",
        autre => autre,
    }
}

/// (v491) Ce qu'écrit une ligne du menu « … ».
fn nom(l: Ligne) -> &'static str {
    match l {
        Ligne::Une(Action::FpsScreenshot) => "Capture d'écran",
        Ligne::Une(a) => a.label(),
        Ligne::Zoom => "Zoom",
        Ligne::Joueurs => "Liste des joueurs",
    }
}

/// (v491) La ligne du menu « … » sous le doigt.
fn ligne_sous(c: &Cadre, pos: (f32, f32)) -> Option<Ligne> {
    lignes(c)
        .into_iter()
        .find(|l| dans_rect(l.1, pos))
        .map(|l| l.0)
}

fn dans(centre: (f32, f32), r: f32, pos: (f32, f32)) -> bool {
    (pos.0 - centre.0).hypot(pos.1 - centre.1) <= r
}

fn dans_rect(r: [f32; 4], pos: (f32, f32)) -> bool {
    pos.0 >= r[0] && pos.0 < r[0] + r[2] && pos.1 >= r[1] && pos.1 < r[1] + r[3]
}

/// (v490) Le bouton ✕ qui ferme ce qui est ouvert par-dessus le jeu (inventaire, coffre, tchat,
/// menu d'achat) : au clavier c'est E ou Échap, au doigt il n'y avait rien, et le bouton
/// « sac » enfermait le joueur dans l'inventaire. À la place du bouton pause (en haut à
/// droite, dans les bords sûrs) : son centre et son rayon, en pixels.
pub fn fermer(c: &Cadre) -> ((f32, f32), f32) {
    let (petit, ecart) = (PETIT_DP * c.dp, ECART_DP * c.dp);
    let x1 = c.size.0 - c.bords[2] - ecart;
    let y0 = c.bords[1] + ecart;
    ((x1 - petit, y0 + petit), petit)
}

/// (v490) Le doigt (ou le clic) `pos` est-il sur le bouton ✕ ?
pub fn sur_fermer(c: &Cadre, pos: (f32, f32)) -> bool {
    let (centre, r) = fermer(c);
    dans(centre, r + 6.0 * c.dp, pos)
}

/// (v490) Dessine le bouton ✕ (voir `fermer`).
pub fn dessine_fermer(ui: &mut Ui, c: &Cadre) {
    let (centre, r) = fermer(c);
    let dp = c.dp;
    disque(ui, centre, r, [0.0, 0.0, 0.0, 0.45]);
    anneau(ui, centre, r, 2.0 * dp, [1.0, 1.0, 1.0, 0.55]);
    croix(
        ui,
        centre,
        r * 0.36,
        (2.6 * dp).max(1.5),
        [1.0, 1.0, 1.0, 0.9],
    );
}

/// Le bouton sous le doigt (avec 6 dp de marge autour : un pouce est large).
/// (v495) RÈGLE DES BOUTONS DU JEU (`claude/regles-des-boutons.md`) : ce bouton fait-il son
/// action au doigt levé (posé et levé sur lui) ? Oui pour les boutons d'action (pause, tchat,
/// infos, caméra, sac, achat, « … », micro, oui, non) ; non pour les commandes du jeu, qui
/// partent au doigt posé comme leur touche ou se tiennent (sauter, s'accroupir, tirer, viser,
/// recharger, changer d'arme, utiliser, signaler, les scores).
fn au_relacher(b: Bouton) -> bool {
    !matches!(
        b,
        Bouton::Saut
            | Bouton::Accroupi
            | Bouton::Tir
            | Bouton::Lunette
            | Bouton::Recharge
            | Bouton::Arme
            | Bouton::Utiliser
            | Bouton::Ping
            | Bouton::Scores
    )
}

/// (v526) D'abord le bouton qui est vraiment sous le doigt (dans l'ordre de la liste : « sauter »
/// et « s'accroupir » avant le rond des deux à la fois, derrière eux), puis seulement celui dont
/// le doigt touche la marge de 6 dp : un doigt dans le rond, hors des deux, va au rond, même
/// dans la marge de l'un d'eux (en FPS, ils ne sont qu'à 12 dp l'un de l'autre).
fn bouton_sous(boutons: &[(Bouton, (f32, f32), f32)], pos: (f32, f32), dp: f32) -> Option<Bouton> {
    boutons
        .iter()
        .find(|(_, c, r)| dans(*c, *r, pos))
        .or_else(|| boutons.iter().find(|(_, c, r)| dans(*c, r + 6.0 * dp, pos)))
        .map(|b| b.0)
}

/// La case de la barre d'objets sous le doigt (construction).
fn case_sous(c: &Cadre, pos: (f32, f32)) -> Option<usize> {
    let (x, y, case, n) = c.barre?;
    // (Un peu plus haut que la case : elle est basse sous le doigt.)
    let dedans = pos.1 >= y - case * 0.35 && pos.1 <= y + case * 1.2;
    (dedans && pos.0 >= x && pos.0 < x + case * n as f32).then(|| ((pos.0 - x) / case) as usize)
}

/// Un disque plein, en tranches qui ne se recouvrent pas (transparence égale partout).
pub fn disque(ui: &mut Ui, c: (f32, f32), r: f32, couleur: [f32; 4]) {
    if r < 0.5 || couleur[3] <= 0.0 {
        return;
    }
    let pas = (r / 14.0).max(1.0);
    let mut y = -r;
    while y < r {
        let h = pas.min(r - y);
        let m = y + h / 2.0;
        let demi = (r * r - m * m).max(0.0).sqrt();
        ui.rect(c.0 - demi, c.1 + y, 2.0 * demi, h, couleur);
        y += h;
    }
}

/// Un anneau d'épaisseur `e`, vers l'intérieur du rayon `r`, en tranches aussi.
pub fn anneau(ui: &mut Ui, c: (f32, f32), r: f32, e: f32, couleur: [f32; 4]) {
    if r < 1.0 || couleur[3] <= 0.0 {
        return;
    }
    let dedans = (r - e).max(0.0);
    let pas = (r / 22.0).max(1.0);
    let mut y = -r;
    while y < r {
        let h = pas.min(r - y);
        let m = y + h / 2.0;
        let dehors = (r * r - m * m).max(0.0).sqrt();
        let creux = (dedans * dedans - m * m).max(0.0).sqrt();
        if creux <= 0.0 {
            ui.rect(c.0 - dehors, c.1 + y, 2.0 * dehors, h, couleur);
        } else {
            ui.rect(c.0 - dehors, c.1 + y, dehors - creux, h, couleur);
            ui.rect(c.0 + creux, c.1 + y, dehors - creux, h, couleur);
        }
        y += h;
    }
}

/// (v526) Ce qui reste des segments `[a, b]` d'une ligne de pixels (à la hauteur `y`) hors des
/// disques `trous` (centre, rayon).
/// (v526) La taille du « + » du rond des deux à la fois, en part de son rayon (`icone` : ses
/// branches font 0,42 de cette taille de chaque côté).
const PLUS_PART: f32 = 0.55;

/// (v528) Où poser le « + » du rond des deux à la fois (centre `m`, rayon `r`), devant lequel
/// sont « sauter » et « s'accroupir » (`devant`) : le plus en haut à gauche possible, là où il
/// se voit en entier (ses quatre branches dans le rond, hors des deux autres, avec une marge).
/// Rien ne tient (des boutons qui se recouvrent trop) : au milieu du côté du rond tourné vers le
/// haut à gauche, comme avant.
fn place_du_plus(m: (f32, f32), r: f32, devant: &[((f32, f32), f32)], dp: f32) -> (f32, f32) {
    let u = r * PLUS_PART * 0.42;
    let trait_ = (2.6 * dp).max(1.5);
    let (marge_rond, marge_boutons) = (trait_ * 0.5 + 1.5 * dp, trait_ * 0.5 + 3.0 * dp);
    let se_voit = |p: (f32, f32)| {
        (p.0 - m.0).hypot(p.1 - m.1) <= r - marge_rond
            && devant
                .iter()
                .all(|&(c, rc)| (p.0 - c.0).hypot(p.1 - c.1) >= rc + marge_boutons)
    };
    let tient = |c: (f32, f32)| {
        [(0.0, 0.0), (-u, 0.0), (u, 0.0), (0.0, -u), (0.0, u)]
            .iter()
            .all(|d| se_voit((c.0 + d.0, c.1 + d.1)))
    };
    const PAS: i32 = 16;
    let mut mieux: Option<((f32, f32), f32)> = None;
    for i in -PAS..=PAS {
        for j in -PAS..=PAS {
            let (dx, dy) = (r * i as f32 / PAS as f32, r * j as f32 / PAS as f32);
            let c = (m.0 + dx, m.1 + dy);
            if !tient(c) {
                continue;
            }
            // En haut à gauche : vers −x et −y à la fois.
            let note = -(dx + dy);
            if mieux.is_none_or(|(_, n)| note > n) {
                mieux = Some((c, note));
            }
        }
    }
    if let Some((c, _)) = mieux {
        return c;
    }
    let [(p, _), (q, _)] = devant[..] else {
        return m;
    };
    let (ax, ay) = (q.0 - p.0, q.1 - p.1);
    let l = ax.hypot(ay).max(1e-3);
    let (mut nx, mut ny) = (-ay / l, ax / l);
    if nx + ny > 0.0 {
        (nx, ny) = (-nx, -ny);
    }
    (m.0 + nx * r * 0.62, m.1 + ny * r * 0.62)
}

fn hors_des(mut morceaux: Vec<(f32, f32)>, y: f32, trous: &[((f32, f32), f32)]) -> Vec<(f32, f32)> {
    for &((tx, ty), tr) in trous {
        let dy = y - ty;
        if dy.abs() >= tr {
            continue;
        }
        let demi = (tr * tr - dy * dy).sqrt();
        let (g, d) = (tx - demi, tx + demi);
        morceaux = morceaux
            .into_iter()
            .flat_map(|(a, b)| {
                let mut reste = Vec::with_capacity(2);
                if a < g.min(b) {
                    reste.push((a, g.min(b)));
                }
                if b > d.max(a) {
                    reste.push((d.max(a), b));
                }
                reste
            })
            .collect();
    }
    morceaux
}

/// (v526) Un disque plein (comme `disque`) dont rien ne se dessine dans les disques `trous`.
pub fn disque_hors(
    ui: &mut Ui,
    c: (f32, f32),
    r: f32,
    couleur: [f32; 4],
    trous: &[((f32, f32), f32)],
) {
    if r < 0.5 || couleur[3] <= 0.0 {
        return;
    }
    let pas = (r / 14.0).max(1.0);
    let mut y = -r;
    while y < r {
        let h = pas.min(r - y);
        let m = y + h / 2.0;
        let demi = (r * r - m * m).max(0.0).sqrt();
        for (a, b) in hors_des(vec![(c.0 - demi, c.0 + demi)], c.1 + m, trous) {
            ui.rect(a, c.1 + y, b - a, h, couleur);
        }
        y += h;
    }
}

/// (v526) Un anneau (comme `anneau`) dont rien ne se dessine dans les disques `trous`.
pub fn anneau_hors(
    ui: &mut Ui,
    c: (f32, f32),
    r: f32,
    e: f32,
    couleur: [f32; 4],
    trous: &[((f32, f32), f32)],
) {
    if r < 1.0 || couleur[3] <= 0.0 {
        return;
    }
    let dedans = (r - e).max(0.0);
    let pas = (r / 22.0).max(1.0);
    let mut y = -r;
    while y < r {
        let h = pas.min(r - y);
        let m = y + h / 2.0;
        let dehors = (r * r - m * m).max(0.0).sqrt();
        let creux = (dedans * dedans - m * m).max(0.0).sqrt();
        let morceaux = if creux <= 0.0 {
            vec![(c.0 - dehors, c.0 + dehors)]
        } else {
            vec![(c.0 - dehors, c.0 - creux), (c.0 + creux, c.0 + dehors)]
        };
        for (a, b) in hors_des(morceaux, c.1 + m, trous) {
            ui.rect(a, c.1 + y, b - a, h, couleur);
        }
        y += h;
    }
}

/// Une croix de demi-largeur `u`.
fn croix(ui: &mut Ui, c: (f32, f32), u: f32, t: f32, couleur: [f32; 4]) {
    ui.line(c.0 - u, c.1 - u, c.0 + u, c.1 + u, t, couleur);
    ui.line(c.0 - u, c.1 + u, c.0 + u, c.1 - u, t, couleur);
}

/// Le dessin d'un bouton, fait de traits et de rectangles (pas de texte à lire, pas d'image
/// à charger).
fn icone(ui: &mut Ui, b: Bouton, c: (f32, f32), r: f32, couleur: [f32; 4], dp: f32) {
    let t = (2.6 * dp).max(1.5);
    let u = r * 0.42;
    match b {
        // Un chevron vers le haut.
        Bouton::Saut => {
            ui.line(c.0 - u, c.1 + u * 0.45, c.0, c.1 - u * 0.55, t, couleur);
            ui.line(c.0, c.1 - u * 0.55, c.0 + u, c.1 + u * 0.45, t, couleur);
        }
        // Un chevron vers le bas.
        Bouton::Accroupi => {
            ui.line(c.0 - u, c.1 - u * 0.45, c.0, c.1 + u * 0.55, t, couleur);
            ui.line(c.0, c.1 + u * 0.55, c.0 + u, c.1 - u * 0.45, t, couleur);
        }
        // Deux barres.
        Bouton::Pause => {
            let (l, h) = (u * 0.42, u * 1.5);
            ui.rect(c.0 - u * 0.62, c.1 - h / 2.0, l, h, couleur);
            ui.rect(c.0 + u * 0.62 - l, c.1 - h / 2.0, l, h, couleur);
        }
        // Une bulle : un cadre, sa pointe, deux lignes de texte.
        Bouton::Tchat => {
            let (l, h) = (u * 2.1, u * 1.4);
            let (x, y) = (c.0 - l / 2.0, c.1 - h / 2.0 - u * 0.15);
            cadre(ui, x, y, l, h, t * 0.8, couleur);
            ui.line(
                x + l * 0.22,
                y + h,
                x + l * 0.12,
                y + h + u * 0.5,
                t * 0.8,
                couleur,
            );
            ui.rect(x + l * 0.2, y + h * 0.3, l * 0.6, t * 0.7, couleur);
            ui.rect(x + l * 0.2, y + h * 0.6, l * 0.4, t * 0.7, couleur);
        }
        // Un « i ».
        Bouton::Infos => {
            ui.rect(c.0 - t / 2.0, c.1 - u * 0.25, t, u * 1.1, couleur);
            ui.rect(c.0 - t / 2.0, c.1 - u * 0.85, t, t, couleur);
        }
        // Un appareil photo : le boîtier, le viseur, l'objectif.
        Bouton::Camera => {
            let (l, h) = (u * 2.0, u * 1.3);
            let (x, y) = (c.0 - l / 2.0, c.1 - h / 2.0 + u * 0.15);
            cadre(ui, x, y, l, h, t * 0.8, couleur);
            ui.rect(x + l * 0.3, y - u * 0.3, l * 0.4, u * 0.3, couleur);
            let o = h * 0.22;
            ui.rect(c.0 - o, y + h / 2.0 - o, 2.0 * o, 2.0 * o, couleur);
        }
        // Le « $ » des jeux de tir, en traits.
        Bouton::Achat => {
            let (l, h) = (u * 1.5, u * 1.7);
            let (x, y) = (c.0 - l / 2.0, c.1 - h / 2.0);
            ui.rect(x, y, l, t, couleur);
            ui.rect(x, y, t, h / 2.0, couleur);
            ui.rect(x, y + h / 2.0 - t / 2.0, l, t, couleur);
            ui.rect(x + l - t, y + h / 2.0, t, h / 2.0, couleur);
            ui.rect(x, y + h - t, l, t, couleur);
            ui.rect(c.0 - t / 2.0, y - u * 0.3, t, h + u * 0.6, couleur);
        }
        // Les cases de l'inventaire : trois par trois.
        Bouton::Sac => {
            let p = u * 0.46;
            for j in 0..3 {
                for i in 0..3 {
                    let x = c.0 + (i as f32 - 1.0) * (p + u * 0.24) - p / 2.0;
                    let y = c.1 + (j as f32 - 1.0) * (p + u * 0.24) - p / 2.0;
                    ui.rect(x, y, p, p, couleur);
                }
            }
        }
        // Une cible : un rond, un point.
        Bouton::Tir => {
            anneau(ui, c, u * 1.15, t * 0.9, couleur);
            disque(ui, c, u * 0.34, couleur);
        }
        // Une lunette : un rond et son réticule.
        Bouton::Lunette => {
            anneau(ui, c, u * 1.1, t * 0.8, couleur);
            ui.rect(c.0 - u * 1.1, c.1 - t * 0.35, u * 2.2, t * 0.7, couleur);
            ui.rect(c.0 - t * 0.35, c.1 - u * 1.1, t * 0.7, u * 2.2, couleur);
        }
        // Recharger : une cartouche (son étui, sa balle) et une flèche qui remonte.
        Bouton::Recharge => {
            let (l, h) = (u * 0.7, u * 1.5);
            ui.rect(c.0 - u * 0.75, c.1 - h * 0.3, l, h * 0.8, couleur);
            ui.rect(
                c.0 - u * 0.75 + l * 0.2,
                c.1 - h * 0.5,
                l * 0.6,
                h * 0.2,
                couleur,
            );
            ui.rect(c.0 + u * 0.45 - t / 2.0, c.1 - h * 0.3, t, h * 0.8, couleur);
            ui.line(
                c.0 + u * 0.05,
                c.1 - h * 0.1,
                c.0 + u * 0.45,
                c.1 - h * 0.5,
                t,
                couleur,
            );
            ui.line(
                c.0 + u * 0.45,
                c.1 - h * 0.5,
                c.0 + u * 0.85,
                c.1 - h * 0.1,
                t,
                couleur,
            );
        }
        // Changer d'arme : deux flèches, l'une vers la droite, l'autre vers la gauche.
        Bouton::Arme => {
            for (y, sens) in [(-u * 0.4, 1.0f32), (u * 0.4, -1.0)] {
                ui.rect(c.0 - u * 0.8, c.1 + y - t / 2.0, u * 1.6, t, couleur);
                let p = c.0 + sens * u * 0.8;
                ui.line(
                    p,
                    c.1 + y,
                    p - sens * u * 0.45,
                    c.1 + y - u * 0.35,
                    t,
                    couleur,
                );
                ui.line(
                    p,
                    c.1 + y,
                    p - sens * u * 0.45,
                    c.1 + y + u * 0.35,
                    t,
                    couleur,
                );
            }
        }
        // Utiliser : une main ouverte (la paume, quatre doigts, le pouce).
        Bouton::Utiliser => {
            let x = c.0 - u * 0.62;
            let y = c.1 - u * 0.05;
            ui.rect(x, y, u * 1.0, u * 0.95, couleur);
            for (i, haut) in [0.7f32, 0.95, 0.9, 0.65].into_iter().enumerate() {
                ui.rect(
                    x + i as f32 * u * 0.265,
                    y - haut * u,
                    u * 0.205,
                    haut * u + 1.0,
                    couleur,
                );
            }
            ui.line(
                x + u * 0.95,
                y + u * 0.55,
                x + u * 1.4,
                y + u * 0.05,
                u * 0.26,
                couleur,
            );
        }
        // Un micro : la capsule, son arceau, son pied.
        Bouton::Micro => {
            let (l, h) = (u * 0.6, u * 1.1);
            ui.rect(c.0 - l / 2.0, c.1 - u * 0.95, l, h, couleur);
            ui.rect(c.0 - u * 0.62, c.1 - u * 0.2, t * 0.7, u * 0.5, couleur);
            ui.rect(
                c.0 + u * 0.62 - t * 0.7,
                c.1 - u * 0.2,
                t * 0.7,
                u * 0.5,
                couleur,
            );
            ui.rect(c.0 - u * 0.62, c.1 + u * 0.3, u * 1.24, t * 0.7, couleur);
            ui.rect(c.0 - t * 0.35, c.1 + u * 0.3, t * 0.7, u * 0.55, couleur);
            ui.rect(c.0 - u * 0.4, c.1 + u * 0.85, u * 0.8, t * 0.7, couleur);
        }
        // Les scores : trois lignes d'un tableau.
        Bouton::Scores => {
            for j in -1..=1 {
                let y = c.1 + j as f32 * u * 0.62 - t * 0.4;
                ui.rect(c.0 - u, y, u * 0.35, t * 0.8, couleur);
                ui.rect(c.0 - u * 0.45, y, u * 1.45, t * 0.8, couleur);
            }
        }
        // Signaler : un point d'exclamation.
        Bouton::Ping => {
            ui.rect(c.0 - t * 0.6, c.1 - u * 0.95, t * 1.2, u * 1.2, couleur);
            ui.rect(c.0 - t * 0.6, c.1 + u * 0.55, t * 1.2, t * 1.2, couleur);
        }
        // Oui : une coche.
        Bouton::Oui => {
            ui.line(c.0 - u * 0.8, c.1, c.0 - u * 0.2, c.1 + u * 0.6, t, couleur);
            ui.line(
                c.0 - u * 0.2,
                c.1 + u * 0.6,
                c.0 + u * 0.9,
                c.1 - u * 0.6,
                t,
                couleur,
            );
        }
        // Non : une croix.
        Bouton::Non => croix(ui, c, u * 0.7, t, couleur),
        // Plein écran : les quatre coins d'un cadre.
        Bouton::Tele => {
            let (l, h, k) = (u * 1.05, u * 0.8, u * 0.5);
            for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let (x, y) = (c.0 + sx * l, c.1 + sy * h);
                ui.rect(x.min(x - sx * k), y - t * 0.4, k, t * 0.8, couleur);
                ui.rect(x - t * 0.4, y.min(y - sy * k), t * 0.8, k, couleur);
            }
        }
        // Le menu « … » : trois points.
        Bouton::Plus => {
            for i in -1..=1 {
                disque(ui, (c.0 + i as f32 * u * 0.75, c.1), t * 0.8, couleur);
            }
        }
        // (v526) Les deux à la fois : un « + » (dessiné, v528, en haut à gauche du rond, là où
        // il se voit : `place_du_plus`).
        Bouton::SautAccroupi => {
            ui.rect(c.0 - u, c.1 - t * 0.5, 2.0 * u, t, couleur);
            ui.rect(c.0 - t * 0.5, c.1 - u, t, 2.0 * u, couleur);
        }
    }
}

/// Le tour d'un rectangle.
fn cadre(ui: &mut Ui, x: f32, y: f32, l: f32, h: f32, t: f32, couleur: [f32; 4]) {
    ui.rect(x, y, l, t, couleur);
    ui.rect(x, y + h - t, l, t, couleur);
    ui.rect(x, y + t, t, h - 2.0 * t, couleur);
    ui.rect(x + l - t, y + t, t, h - 2.0 * t, couleur);
}

/// (v490) Où vise le doigt posé à `pos` sur un écran de `size` pixels : la direction, pour
/// une caméra qui regarde vers `avant` (unitaire), d'ouverture verticale `fov` (degrés).
/// Rend le lacet et le tangage du joueur qui regarderait par là (voir `Player::look_dir`).
pub fn visee(pos: (f32, f32), size: (f32, f32), avant: glam::Vec3, fov: f32) -> (f32, f32) {
    let t = (fov.to_radians() / 2.0).tan();
    let aspect = size.0 / size.1.max(1.0);
    let x = (2.0 * pos.0 / size.0.max(1.0) - 1.0) * t * aspect;
    let y = (1.0 - 2.0 * pos.1 / size.1.max(1.0)) * t;
    let droite = avant.cross(glam::Vec3::Y).normalize_or_zero();
    let haut = droite.cross(avant);
    let d = (avant + droite * x + haut * y).normalize_or_zero();
    (d.x.atan2(-d.z), d.y.clamp(-1.0, 1.0).asin())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cadre_essai(fps: bool) -> Cadre {
        Cadre {
            size: (2400.0, 1080.0),
            bords: [140.0, 0.0, 140.0, 63.0],
            dp: 2.625,
            fps,
            achat: false,
            vol: false,
            barre: (!fps).then_some((930.0, 945.0, 60.0, 9)),
            vote: None,
            zones: Vec::new(),
            utiliser: false,
            discret: false,
            tele: false,
            vue_vitesse: 2.0,
            taille: 1.0,
            gaucher: false,
            miroir: false,
        }
    }

    fn doigt(id: u64, phase: FingerPhase, x: f32, y: f32) -> Finger {
        Finger {
            id,
            phase,
            pos: (x, y),
        }
    }

    fn ou(c: &Cadre, q: Bouton) -> (f32, f32) {
        boutons(c).iter().find(|x| x.0 == q).unwrap().1
    }

    /// (v518) Gaucher : tout est retourné de gauche à droite. Le pouce droit marche (le joystick
    /// de marche à droite, son sens remis à l'endroit), le gauche regarde ; les boutons sont à
    /// gauche, à la même hauteur, et une tape revient où le doigt a touché.
    #[test]
    fn un_gaucher_a_tout_de_l_autre_cote() {
        let droitier = cadre_essai(true);
        let gaucher = Cadre {
            gaucher: true,
            ..droitier.clone()
        };
        let w = droitier.size.0;
        // Le bouton de tir : de l'autre côté, à la même hauteur.
        let feu = ou(&droitier, Bouton::Tir);
        let miroir = ou(&gaucher.miroir(), Bouton::Tir);
        assert_eq!(miroir, feu, "le miroir d'un gaucher est un droitier");
        // Pouce droit sur la droite de l'écran, poussé vers la droite : on marche à droite.
        let mut t = Tactile::default();
        let (x0, y0) = (w * 0.8, 800.0);
        t.image(&[doigt(1, FingerPhase::Down, x0, y0)], &gaucher, 0.016);
        let s = t.image(
            &[doigt(1, FingerPhase::Move, x0 + 60.0, y0)],
            &gaucher,
            0.016,
        );
        assert!(
            s.marche.0 > 0.3 && s.marche.1.abs() < 0.01,
            "le joystick de marche est à droite : {:?}",
            s.marche
        );
        assert_eq!(s.vue, (0.0, 0.0));
        t.image(&[doigt(1, FingerPhase::Up, x0 + 60.0, y0)], &gaucher, 0.016);
        // Pouce gauche poussé vers la droite : la vue tourne à droite (comme pour un droitier).
        let mut d = Tactile::default();
        // (Loin des boutons, qui sont à gauche.)
        let (x1, y1) = (w * 0.4, 450.0);
        d.image(&[doigt(2, FingerPhase::Down, x1, y1)], &gaucher, 0.016);
        let s = d.image(&[doigt(2, FingerPhase::Move, x1 + 80.0, y1)], &gaucher, 0.5);
        assert_eq!(s.marche, (0.0, 0.0));
        assert!(
            s.vue_deg.0 > 0.0,
            "la vue tourne à droite : {:?}",
            s.vue_deg
        );
        // Le tir, touché là où il est pour un gaucher : il tire.
        let mut f = Tactile::default();
        let p = (w - feu.0, feu.1);
        let s = f.image(&[doigt(3, FingerPhase::Down, p.0, p.1)], &gaucher, 0.016);
        assert!(s.tenues.contains(&Action::FpsFire), "{:?}", s.tenues);
        // Les noms de la liste des commandes suivent.
        assert_eq!(du_bon_cote("Pouce gauche", true), "Pouce droit");
        assert_eq!(du_bon_cote("Pouce gauche", false), "Pouce gauche");
        // Le coin des boutons du haut passe à gauche.
        let coin = coin_des_boutons(&gaucher);
        assert!(coin[0] < w / 2.0 && coin[0] >= gaucher.bords[0], "{coin:?}");
    }

    /// (v518) La taille des boutons : plus gros ou plus petits, bornés de 0,75 à 1,5.
    #[test]
    fn la_taille_des_boutons_se_regle() {
        let c = cadre_essai(true);
        let r = |taille: f32| {
            let c = Cadre {
                taille,
                ..c.clone()
            };
            boutons(&c).iter().find(|x| x.0 == Bouton::Tir).unwrap().2
        };
        assert!((r(1.5) / r(1.0) - 1.5).abs() < 1e-4);
        assert!((r(0.75) / r(1.0) - 0.75).abs() < 1e-4);
        assert_eq!(r(9.0), r(1.5));
        assert_eq!(r(f32::NAN), r(1.0));
        // Un iPhone en paysage (390 points de haut) : les boutons du bas grossissent tant
        // qu'ils ne touchent pas ceux du haut, puis s'arrêtent (jamais sous la taille de base).
        let iphone = Cadre {
            size: (2532.0, 1170.0),
            bords: [141.0, 0.0, 141.0, 63.0],
            dp: 3.0,
            achat: true,
            ..c.clone()
        };
        for fps in [true, false] {
            for t in [1.0f32, 1.2, 1.5] {
                let c = Cadre {
                    fps,
                    taille: t,
                    tele: !fps,
                    ..iphone.clone()
                };
                let v = boutons(&c);
                let base = disposition(&c, 1.0);
                for i in 0..v.len() {
                    for j in i + 1..v.len() {
                        let d = |v: &[(Bouton, (f32, f32), f32)]| {
                            (v[i].1 .0 - v[j].1 .0).hypot(v[i].1 .1 - v[j].1 .1) - v[i].2 - v[j].2
                        };
                        assert!(
                            d(&base) < 0.0 || d(&v) >= 0.0,
                            "{:?} et {:?} se touchent (taille {t})",
                            v[i].0,
                            v[j].0
                        );
                    }
                }
                let r = v.iter().find(|x| x.0 == Bouton::Saut).unwrap().2;
                assert!(r >= GROS_DP * 3.0 - 1e-3, "jamais sous la taille de base");
                // Sur un iPhone, la taille réglée est à peu près celle qu'on a (les boutons d'achat
                // et de la télé, s'ils ne tiennent plus au-dessus de « sauter », vont en haut ; la
                // moitié gauche reste au pouce de marche).
                assert!(r >= GROS_DP * 3.0 * t.min(1.4) - 1e-3, "taille {t} : {r}");
                // Et rien dans la moitié du pouce de marche.
                for (q, (x, _), rq) in &v {
                    assert!(
                        x - rq >= c.size.0 / 2.0,
                        "{q:?} dans la moitié gauche (taille {t})"
                    );
                }
            }
        }
        // Les plus gros restent dans l'écran.
        let gros = Cadre {
            taille: 1.5,
            ..c.clone()
        };
        for (q, (x, y), r) in boutons(&gros) {
            assert!(
                x - r >= 0.0 && x + r <= gros.size.0 && y - r >= 0.0 && y + r <= gros.size.1,
                "{q:?} sort de l'écran"
            );
        }
    }

    /// « Si on touche nettement un endroit où on peut poser un bloc, pose le bloc » : une tape
    /// brève et sans glissé, à droite, pose là où le doigt a touché ; la vue ne tourne pas.
    #[test]
    fn une_tape_nette_pose_la_ou_le_doigt_touche() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        let s = t.image(&[doigt(1, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        assert_eq!((s.tape, s.appui, s.vue_deg), (None, None, (0.0, 0.0)));
        // Le doigt tremble de quelques pixels, puis se lève 0,1 s après.
        let s = t.image(&[doigt(1, FingerPhase::Move, 1504.0, 397.0)], &c, 0.08);
        assert_eq!(
            (s.tape, s.vue_deg),
            (None, (0.0, 0.0)),
            "un tremblement ne tourne pas la vue"
        );
        let s = t.image(&[doigt(1, FingerPhase::Up, 1504.0, 397.0)], &c, 0.016);
        assert_eq!(s.tape, Some((1500.0, 400.0)));
        assert_eq!(s.appui, None);
        // Posé et levé dans la même image (une image longue) : une tape aussi.
        let s = t.image(
            &[
                doigt(2, FingerPhase::Down, 1700.0, 500.0),
                doigt(2, FingerPhase::Up, 1700.0, 500.0),
            ],
            &c,
            0.05,
        );
        assert_eq!(s.tape, Some((1700.0, 500.0)));
    }

    /// « Si on appuie un peu nettement puis qu'on reste sur la hitbox du bloc, ça commence à
    /// casser ; si je reste appuyé, ça commence directement à casser le bloc suivant » : le
    /// doigt resté posé casse, image après image, là où il est, sans tourner la vue ; levé,
    /// plus rien, et pas de bloc posé.
    #[test]
    fn rester_appuye_casse_tant_que_le_doigt_reste() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        let mut s = t.image(&[doigt(1, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        let mut images = 0;
        while s.appui.is_none() {
            assert!(!s.appui_debut);
            s = t.image(&[], &c, 0.016);
            images += 1;
            assert!(images < 40, "l'appui ne vient pas");
        }
        assert!(
            (images as f32 * 0.016 - APPUI_S).abs() < 0.04,
            "après {APPUI_S} s : {images} images"
        );
        assert!(s.appui_debut);
        assert_eq!(s.appui, Some((1500.0, 400.0)));
        // Il reste : il casse toujours (le jeu enchaîne le bloc suivant) ; il se promène sur
        // les blocs : la visée le suit, la vue ne tourne pas.
        let s = t.image(&[doigt(1, FingerPhase::Move, 1560.0, 430.0)], &c, 0.016);
        assert_eq!(
            (s.appui, s.appui_debut, s.vue_deg),
            (Some((1560.0, 430.0)), false, (0.0, 0.0))
        );
        let s = t.image(&[doigt(1, FingerPhase::Up, 1560.0, 430.0)], &c, 0.016);
        assert_eq!(
            (s.appui, s.tape),
            (None, None),
            "lever le doigt ne pose rien"
        );
    }

    /// (v513) Le joystick de droite est un vrai joystick : poussé, la vue tourne tant qu'il
    /// l'est (même le pouce immobile), d'autant plus vite qu'il est poussé loin, au plus vite à
    /// fond (`VUE_DEG_S` × la vitesse réglée) ; il ne pose ni ne casse rien ; revenu au centre,
    /// la vue s'arrête.
    #[test]
    fn le_joystick_de_droite_tourne_la_vue_tant_qu_il_est_pousse() {
        let c = cadre_essai(false);
        let r = MANCHE_DP * c.dp;
        let mut t = Tactile::default();
        t.image(&[doigt(1, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        // Poussé à fond vers la droite (plus loin que l'anneau : à fond, pas plus).
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 1500.0 + 2.0 * r, 400.0)],
            &c,
            0.1,
        );
        let fond = VUE_DEG_S.0 * c.vue_vitesse * 0.1;
        assert!(
            (s.vue_deg.0 - fond).abs() < 1e-3 && s.vue_deg.1 == 0.0,
            "{:?}",
            s.vue_deg
        );
        // Le pouce reste là : la vue tourne encore, image après image.
        for _ in 0..30 {
            let s = t.image(&[], &c, 0.1);
            assert!((s.vue_deg.0 - fond).abs() < 1e-3);
            assert_eq!((s.appui, s.tape), (None, None));
        }
        // À moitié poussé, vers le haut : plus lentement (la courbe des sticks).
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 1500.0, 400.0 - 0.5 * r)],
            &c,
            0.1,
        );
        assert!(s.vue_deg.1 < 0.0 && -s.vue_deg.1 < VUE_DEG_S.1 * c.vue_vitesse * 0.1 * 0.5);
        assert!(s.vue_deg.0.abs() < 1e-3);
        // Revenu au centre : la vue s'arrête.
        let s = t.image(&[doigt(1, FingerPhase::Move, 1502.0, 401.0)], &c, 0.1);
        assert_eq!(s.vue_deg, (0.0, 0.0));
        let s = t.image(&[doigt(1, FingerPhase::Up, 1502.0, 401.0)], &c, 0.016);
        assert_eq!((s.appui, s.tape), (None, None));
        // La vitesse réglée (Commandes → Tactile) : deux fois moins vite à x1 qu'à x2.
        let lent = Cadre {
            vue_vitesse: 1.0,
            ..cadre_essai(false)
        };
        let mut t = Tactile::default();
        t.image(&[doigt(1, FingerPhase::Down, 1500.0, 400.0)], &lent, 0.016);
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 1500.0 + 2.0 * r, 400.0)],
            &lent,
            0.1,
        );
        assert!((s.vue_deg.0 - fond / 2.0).abs() < 1e-3);
        // Et les degrés passent par le chemin de la souris (la lunette les ralentit pareil).
        let i = Tactile::entrees(
            &s,
            &Input::default(),
            &Bindings::default(),
            false,
            0.022 * 1.25,
        );
        assert!((i.mouse_delta.0 - f64::from(fond / 2.0 / (0.022 * 1.25))).abs() < 1e-2);
    }

    /// Le joystick de gauche apparaît où le pouce se pose ; poussé, il donne la direction ; au
    /// centre, rien ; l'autre pouce regarde pendant ce temps. (v491) Poussé loin vers l'avant,
    /// on court ; en FPS, à peine poussé, on marche sans bruit.
    #[test]
    fn le_joystick_gauche_marche_pendant_que_le_droit_regarde() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        t.image(&[doigt(1, FingerPhase::Down, 500.0, 700.0)], &c, 0.016);
        let r = MANCHE_DP * c.dp;
        let s = t.image(&[doigt(1, FingerPhase::Move, 500.0, 700.0 - r)], &c, 0.016);
        assert!(
            (s.marche.1 - 1.0).abs() < 1e-3 && s.marche.0.abs() < 1e-3,
            "{:?}",
            s.marche
        );
        assert!(
            !s.tenues.contains(&Action::Sprint),
            "au bord du rond : pas encore la course"
        );
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 500.0 + 3.0 * r, 700.0)],
            &c,
            0.016,
        );
        assert!(
            (s.marche.0 - 1.0).abs() < 1e-3,
            "plus loin que le bord : à fond, pas plus"
        );
        assert!(
            !s.tenues.contains(&Action::Sprint),
            "sur le côté : on ne court pas"
        );
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 500.0 + r * 0.1, 700.0)],
            &c,
            0.016,
        );
        assert_eq!(s.marche, (0.0, 0.0), "près du centre : rien");
        // L'autre pouce pousse le joystick de droite : la vue tourne, la marche continue.
        t.image(&[doigt(1, FingerPhase::Move, 500.0, 700.0 - r)], &c, 0.016);
        t.image(&[doigt(2, FingerPhase::Down, 1700.0, 500.0)], &c, 0.016);
        t.image(&[doigt(2, FingerPhase::Move, 1760.0, 500.0)], &c, 0.016);
        let s = t.image(&[doigt(2, FingerPhase::Move, 1790.0, 500.0)], &c, 0.016);
        assert!(
            s.vue_deg.0 > 0.0 && s.vue_deg.1.abs() < 1e-3,
            "{:?}",
            s.vue_deg
        );
        assert!(s.marche.1 > 0.99);
        // Poussé loin vers l'avant : on court.
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 500.0, 700.0 - 1.6 * r)],
            &c,
            0.016,
        );
        assert!(s.tenues.contains(&Action::Sprint));
        // Le pouce gauche se lève : on s'arrête.
        let s = t.image(&[doigt(1, FingerPhase::Up, 500.0, 600.0)], &c, 0.016);
        assert_eq!(s.marche, (0.0, 0.0));
        assert!(s.tenues.is_empty());
        // Les touches : avancer tenu, par la touche réglée.
        let keys = Bindings::default();
        let s = Sortie {
            marche: (0.0, 1.0),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, false, 0.0275);
        assert!(keys.held(&i, Action::Forward) && !keys.held(&i, Action::Back));
        assert!(!keys.held(&i, Action::Left) && !keys.held(&i, Action::Right));
        // En diagonale : deux touches.
        let s = Sortie {
            marche: (0.7, 0.7),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, true, 0.0275);
        assert!(keys.held(&i, Action::FpsForward) && keys.held(&i, Action::FpsRight));
        // FPS : à peine poussé, on marche sans bruit ; à fond, non.
        let f = cadre_essai(true);
        let mut t = Tactile::default();
        t.image(&[doigt(1, FingerPhase::Down, 500.0, 700.0)], &f, 0.016);
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 500.0, 700.0 - r * 0.45)],
            &f,
            0.016,
        );
        assert!(s.tenues.contains(&Action::FpsWalk) && s.marche.1 > 0.38);
        let s = t.image(&[doigt(1, FingerPhase::Move, 500.0, 700.0 - r)], &f, 0.016);
        assert!(!s.tenues.contains(&Action::FpsWalk));
    }

    /// (v526) « Au milieu de sneak et jump », un rond derrière les deux : sauter et s'accroupir
    /// à la fois tant qu'il est tenu (sans toucher à la bascule de « s'accroupir ») ; un doigt sur
    /// l'un des deux reste à celui-là ; dans les deux modes. Ce qui se dessine du rond s'arrête
    /// au bord des deux autres (`hors_des`).
    #[test]
    fn entre_sauter_et_s_accroupir_les_deux_a_la_fois() {
        for fps in [false, true] {
            let c = cadre_essai(fps);
            let v = boutons(&c);
            let (saut, bas) = (ou(&c, Bouton::Saut), ou(&c, Bouton::Accroupi));
            let &(_, m, r) = v.iter().find(|b| b.0 == Bouton::SautAccroupi).unwrap();
            assert_eq!(
                v.last().map(|b| b.0),
                Some(Bouton::SautAccroupi),
                "le dernier"
            );
            assert!((m.0 - (saut.0 + bas.0) / 2.0).abs() < 0.01);
            assert!((m.1 - (saut.1 + bas.1) / 2.0).abs() < 0.01);
            let gros = v.iter().find(|b| b.0 == Bouton::Saut).unwrap().2;
            assert!((r - gros * LES_DEUX_PART).abs() < 0.01);
            // Le milieu : les deux.
            assert_eq!(bouton_sous(&v, m, c.dp), Some(Bouton::SautAccroupi));
            let mut t = Tactile::default();
            let s = t.image(&[doigt(1, FingerPhase::Down, m.0, m.1)], &c, 0.016);
            assert!(
                s.saut && s.saut_presse && s.accroupi && s.accroupi_presse,
                "fps {fps}"
            );
            let s = t.image(&[], &c, 0.3);
            assert!(s.saut && s.accroupi && !s.saut_presse, "tenu");
            let s = t.image(&[doigt(1, FingerPhase::Up, m.0, m.1)], &c, 0.016);
            assert!(
                !s.saut && !s.accroupi,
                "levé : debout (la bascule n'a pas bougé)"
            );
            // Sur « sauter » ou « s'accroupir », même au bord tourné vers lui : celui-là seul.
            for (q, centre) in [(Bouton::Saut, saut), (Bouton::Accroupi, bas)] {
                assert_eq!(bouton_sous(&v, centre, c.dp), Some(q));
                let (dx, dy) = (m.0 - centre.0, m.1 - centre.1);
                let l = dx.hypot(dy);
                let bord = (
                    centre.0 + dx / l * gros * 0.95,
                    centre.1 + dy / l * gros * 0.95,
                );
                assert_eq!(bouton_sous(&v, bord, c.dp), Some(q), "{q:?} (fps {fps})");
            }
        }
        // Les morceaux hors des trous : une ligne coupée par un disque au milieu.
        let reste = hors_des(vec![(0.0, 100.0)], 0.0, &[((50.0, 0.0), 10.0)]);
        assert_eq!(reste, vec![(0.0, 40.0), (60.0, 100.0)]);
        assert_eq!(
            hors_des(vec![(0.0, 100.0)], 20.0, &[((50.0, 0.0), 10.0)]),
            vec![(0.0, 100.0)]
        );
        assert!(hors_des(vec![(45.0, 55.0)], 0.0, &[((50.0, 0.0), 10.0)]).is_empty());
    }

    /// (v528) « Le + finalement mets-le en haut à gauche du rond, et écarte à peine plus les
    /// deux ronds principaux, vraiment très peu, vers gauche et droite » (Viendax, 13 décembre) :
    /// le « + » en haut à gauche du rond, tout entier visible (dans le rond, hors des deux
    /// autres), dans les deux modes et à toutes les tailles de boutons ; sauter et s'accroupir à
    /// 4 dp de plus l'un de l'autre.
    #[test]
    fn le_plus_en_haut_a_gauche_et_les_deux_un_peu_plus_ecartes() {
        for fps in [false, true] {
            for taille in [0.75, 1.0, 1.5] {
                let mut c = cadre_essai(fps);
                c.taille = taille;
                let v = boutons(&c);
                let trouve = |b: Bouton| *v.iter().find(|x| x.0 == b).unwrap();
                let (_, saut, gros) = trouve(Bouton::Saut);
                let (_, bas, _) = trouve(Bouton::Accroupi);
                let (_, m, r) = trouve(Bouton::SautAccroupi);
                let devant = [(saut, gros), (bas, gros)];
                let p = place_du_plus(m, r, &devant, c.dp);
                let quoi = format!("fps {fps}, taille {taille}");
                // (En FPS, les deux sont l'un au-dessus de l'autre : à gros boutons, il ne reste
                // de place qu'à gauche, à mi-hauteur.)
                assert!(
                    p.0 < m.0 && p.1 <= m.1,
                    "en haut à gauche ({quoi}) : {p:?} {m:?}"
                );
                if !fps {
                    assert!(p.1 < m.1, "en haut ({quoi})");
                }
                let u = r * PLUS_PART * 0.42;
                for d in [(0.0, 0.0), (-u, 0.0), (u, 0.0), (0.0, -u), (0.0, u)] {
                    let q = (p.0 + d.0, p.1 + d.1);
                    assert!((q.0 - m.0).hypot(q.1 - m.1) < r, "dans le rond ({quoi})");
                    for (centre, rc) in devant {
                        assert!(
                            (q.0 - centre.0).hypot(q.1 - centre.1) > rc + c.dp,
                            "hors des deux autres ({quoi})"
                        );
                    }
                }
                // L'écart entre les deux : 4 dp de plus qu'avant, dans le sens où ils sont rangés.
                let gros_a_1 = GROS_DP * c.dp * taille;
                let ecart = ECART_DP * c.dp;
                if fps {
                    let attendu = 2.0 * gros_a_1 + ecart + ECART_DEUX_DP * c.dp;
                    assert!(
                        ((bas.1 - saut.1) - attendu).abs() < 0.5 || taille > 1.0,
                        "{quoi}"
                    );
                } else {
                    let attendu = 2.0 * gros_a_1 + ecart + ECART_DEUX_DP * c.dp;
                    assert!(
                        ((saut.0 - bas.0) - attendu).abs() < 0.5 || taille > 1.0,
                        "{quoi}"
                    );
                }
            }
        }
    }

    /// Sauter : tenu tant que le doigt est dessus, pressé une fois ; s'accroupir : une tape
    /// accroupit, une tape relève ; en vol, c'est le bouton tenu qui descend.
    #[test]
    fn sauter_se_tient_et_s_accroupir_bascule() {
        let mut c = cadre_essai(false);
        let (saut, bas) = (ou(&c, Bouton::Saut), ou(&c, Bouton::Accroupi));
        let mut t = Tactile::default();
        let s = t.image(&[doigt(1, FingerPhase::Down, saut.0, saut.1)], &c, 0.016);
        assert!(s.saut && s.saut_presse);
        assert_eq!(
            (s.tape, s.appui),
            (None, None),
            "un bouton n'est pas une tape dans le monde"
        );
        let s = t.image(&[], &c, 0.5);
        assert!(
            s.saut && !s.saut_presse && s.appui.is_none(),
            "tenu : pas un appui qui casse"
        );
        let s = t.image(&[doigt(1, FingerPhase::Up, saut.0, saut.1)], &c, 0.016);
        assert!(!s.saut);
        // Une tape très brève (posé et levé dans la même image) : pressé quand même.
        let s = t.image(
            &[
                doigt(1, FingerPhase::Down, saut.0, saut.1),
                doigt(1, FingerPhase::Up, saut.0, saut.1),
            ],
            &c,
            0.016,
        );
        assert!(s.saut && s.saut_presse);
        assert!(!t.image(&[], &c, 0.016).saut);
        // S'accroupir : la bascule.
        let s = t.image(&[doigt(2, FingerPhase::Down, bas.0, bas.1)], &c, 0.016);
        assert!(s.accroupi && s.accroupi_presse);
        let s = t.image(&[doigt(2, FingerPhase::Up, bas.0, bas.1)], &c, 0.016);
        assert!(s.accroupi, "doigt levé : toujours accroupi");
        let s = t.image(&[doigt(2, FingerPhase::Down, bas.0, bas.1)], &c, 0.016);
        assert!(!s.accroupi, "seconde tape : debout");
        t.image(&[doigt(2, FingerPhase::Up, bas.0, bas.1)], &c, 0.016);
        // En vol : tenu, on descend ; levé, plus rien.
        c.vol = true;
        let s = t.image(&[doigt(3, FingerPhase::Down, bas.0, bas.1)], &c, 0.016);
        assert!(s.accroupi);
        assert!(t.image(&[], &c, 0.3).accroupi);
        let s = t.image(&[doigt(3, FingerPhase::Up, bas.0, bas.1)], &c, 0.016);
        assert!(!s.accroupi);
        // Les touches réglées.
        let keys = Bindings::default();
        let s = Sortie {
            saut: true,
            saut_presse: true,
            accroupi: true,
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, false, 0.0275);
        assert!(keys.pressed(&i, Action::Jump) && keys.held(&i, Action::Sneak));
        assert!(!keys.pressed(&i, Action::Sneak));
    }

    /// Les boutons demandés : pause, tchat, infos partout ; caméra (et sac) en construction
    /// seulement ; achat en FPS seulement quand on peut acheter ; (v491) ceux du FPS en FPS
    /// seulement, oui et non pendant un vote. Tous dans les bords sûrs, assez grands, sans se
    /// toucher ; chacun fait son action.
    #[test]
    fn les_boutons_demandes_sont_la_ou_il_faut() {
        let noms = |c: &Cadre| boutons(c).iter().map(|b| b.0).collect::<Vec<_>>();
        let build = cadre_essai(false);
        let mut fps = cadre_essai(true);
        for b in [
            Bouton::Saut,
            Bouton::Accroupi,
            Bouton::Pause,
            Bouton::Tchat,
            Bouton::Infos,
            Bouton::Plus,
            Bouton::Micro,
        ] {
            assert!(
                noms(&build).contains(&b) && noms(&fps).contains(&b),
                "{b:?}"
            );
        }
        assert!(noms(&build).contains(&Bouton::Camera) && noms(&build).contains(&Bouton::Sac));
        assert!(
            !noms(&fps).contains(&Bouton::Camera),
            "pas de caméra en FPS"
        );
        for b in [
            Bouton::Tir,
            Bouton::Lunette,
            Bouton::Recharge,
            Bouton::Arme,
            Bouton::Utiliser,
            Bouton::Scores,
            Bouton::Ping,
        ] {
            assert!(
                noms(&fps).contains(&b) && !noms(&build).contains(&b),
                "{b:?}"
            );
        }
        assert!(!noms(&fps).contains(&Bouton::Achat) && !noms(&build).contains(&Bouton::Achat));
        assert!(!noms(&fps).contains(&Bouton::Oui) && !noms(&fps).contains(&Bouton::Non));
        fps.achat = true;
        fps.vote = Some(1080.0 * 0.35 + 150.0);
        assert!(
            noms(&fps).contains(&Bouton::Achat),
            "achat : en FPS, quand on peut acheter"
        );
        assert!(noms(&fps).contains(&Bouton::Oui) && noms(&fps).contains(&Bouton::Non));
        for c in [build.clone(), fps.clone()] {
            let b = boutons(&c);
            for (q, (x, y), r) in &b {
                // 9 mm au moins pour les gros (160 dp par pouce), 6,5 pour les petits.
                let mm = 2.0 * r / c.dp / 160.0 * 25.4;
                let mini = match q {
                    Bouton::Saut | Bouton::Accroupi | Bouton::Tir => 9.0,
                    Bouton::Achat | Bouton::Lunette | Bouton::Oui | Bouton::Non => 8.0,
                    _ => 6.5,
                };
                assert!(mm >= mini, "{q:?} : {mm:.1} mm");
                assert!(
                    x - r >= c.bords[0] && x + r <= c.size.0 - c.bords[2],
                    "{q:?} hors des bords"
                );
                assert!(
                    y - r >= c.bords[1] && y + r <= c.size.1 - c.bords[3],
                    "{q:?} hors des bords"
                );
                // À droite (la gauche est au joystick), sauf les deux boutons du vote, posés
                // sous son panneau.
                if !matches!(q, Bouton::Oui | Bouton::Non) {
                    assert!(*x > c.size.0 / 2.0, "{q:?} : à droite");
                }
            }
            for (i, a) in b.iter().enumerate() {
                for z in &b[i + 1..] {
                    // (v526) Le rond des deux à la fois est derrière « sauter » et
                    // « s'accroupir » : il ne touche aucun autre bouton.
                    let derriere = |p: Bouton, q: Bouton| {
                        p == Bouton::SautAccroupi && matches!(q, Bouton::Saut | Bouton::Accroupi)
                    };
                    if derriere(a.0, z.0) || derriere(z.0, a.0) {
                        continue;
                    }
                    let d = (a.1 .0 - z.1 .0).hypot(a.1 .1 - z.1 .1);
                    assert!(d >= a.2 + z.2 + 2.0 * c.dp, "{:?} touche {:?}", a.0, z.0);
                }
            }
        }
        // Chaque bouton presse la touche réglée.
        let keys = Bindings::default();
        let mut t = Tactile::default();
        for (q, a) in [
            (Bouton::Infos, Action::Debug),
            (Bouton::Camera, Action::Perspective),
            (Bouton::Sac, Action::Inventory),
            (Bouton::Tchat, Action::Chat),
        ] {
            let (x, y) = ou(&build, q);
            // (v495) La règle des boutons : rien au doigt posé, l'action au doigt levé dessus.
            let s = t.image(&[doigt(9, FingerPhase::Down, x, y)], &build, 0.016);
            assert!(s.boutons.is_empty(), "{q:?} : rien au doigt posé");
            let i = Tactile::entrees(&s, &Input::default(), &keys, false, 0.0275);
            assert!(!keys.pressed(&i, a), "{q:?}");
            let s = t.image(&[doigt(9, FingerPhase::Up, x + 2.0, y)], &build, 0.016);
            assert_eq!(s.boutons, vec![q]);
            assert!(s.tape.is_none());
            let i = Tactile::entrees(&s, &Input::default(), &keys, false, 0.0275);
            assert!(keys.pressed(&i, a), "{q:?}");
            // Posé dessus, levé ailleurs : rien. Une tape brève (posé et levé dans la même
            // image) : l'action.
            t.image(&[doigt(9, FingerPhase::Down, x, y)], &build, 0.016);
            let s = t.image(&[doigt(9, FingerPhase::Up, 500.0, 700.0)], &build, 0.016);
            assert!(s.boutons.is_empty(), "{q:?} : levé ailleurs");
            let s = t.image(
                &[
                    doigt(9, FingerPhase::Down, x, y),
                    doigt(9, FingerPhase::Up, x, y),
                ],
                &build,
                0.016,
            );
            assert_eq!(s.boutons, vec![q]);
        }
        let s = Sortie {
            boutons: vec![Bouton::Pause, Bouton::Achat],
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, true, 0.0275);
        assert!(i.pressed(KeyCode::Escape) && keys.pressed(&i, Action::FpsBuy));
    }

    /// (v491) Le FPS au doigt : tirer se tient (pressé une fois), et glisser dessus vise ; la
    /// lunette, recharger, changer d'arme, signaler : une pression ; (v495) voter : au doigt
    /// levé sur le bouton ; les scores : tant que le doigt reste ; une tape dans le monde ne
    /// tire pas, un doigt posé pour viser non plus.
    #[test]
    fn le_fps_se_joue_au_doigt() {
        let mut c = cadre_essai(true);
        c.vote = Some(528.0);
        let mut t = Tactile::default();
        let tir = ou(&c, Bouton::Tir);
        let s = t.image(&[doigt(1, FingerPhase::Down, tir.0, tir.1)], &c, 0.016);
        assert!(s.pressees.contains(&Action::FpsFire) && s.tenues.contains(&Action::FpsFire));
        let s = t.image(
            &[doigt(1, FingerPhase::Move, tir.0 + 25.0, tir.1 - 10.0)],
            &c,
            0.016,
        );
        // (v513) À la vitesse de la vue au doigt (x2 de base).
        assert_eq!(s.vue, (50.0, -20.0), "glisser sur « tirer » vise");
        assert!(s.tenues.contains(&Action::FpsFire) && !s.pressees.contains(&Action::FpsFire));
        let s = t.image(
            &[doigt(1, FingerPhase::Up, tir.0 + 25.0, tir.1 - 10.0)],
            &c,
            0.016,
        );
        assert!(!s.tenues.contains(&Action::FpsFire));
        // Une tape très brève sur « tirer » (posé et levé dans la même image) : un coup part.
        let s = t.image(
            &[
                doigt(1, FingerPhase::Down, tir.0, tir.1),
                doigt(1, FingerPhase::Up, tir.0, tir.1),
            ],
            &c,
            0.016,
        );
        assert!(s.pressees.contains(&Action::FpsFire) && s.tenues.contains(&Action::FpsFire));
        assert!(t.image(&[], &c, 0.016).tenues.is_empty());
        for (q, a) in [
            (Bouton::Recharge, Action::FpsReload),
            (Bouton::Arme, Action::FpsLastWeapon),
            (Bouton::Ping, Action::FpsPing),
        ] {
            let (x, y) = ou(&c, q);
            let s = t.image(&[doigt(2, FingerPhase::Down, x, y)], &c, 0.016);
            assert_eq!(s.pressees, vec![a], "{q:?}");
            t.image(&[doigt(2, FingerPhase::Up, x, y)], &c, 0.016);
        }
        // (v495) Voter : au doigt levé sur le bouton (la règle des boutons du jeu) ; levé
        // ailleurs, rien.
        for (q, a) in [
            (Bouton::Oui, Action::FpsVoteYes),
            (Bouton::Non, Action::FpsVoteNo),
        ] {
            let (x, y) = ou(&c, q);
            let s = t.image(&[doigt(2, FingerPhase::Down, x, y)], &c, 0.016);
            assert!(s.pressees.is_empty(), "{q:?} : rien au doigt posé");
            let s = t.image(&[doigt(2, FingerPhase::Up, x, y)], &c, 0.016);
            assert_eq!(s.pressees, vec![a], "{q:?}");
            t.image(&[doigt(2, FingerPhase::Down, x, y)], &c, 0.016);
            let s = t.image(&[doigt(2, FingerPhase::Up, 1500.0, 400.0)], &c, 0.016);
            assert!(s.pressees.is_empty(), "{q:?} : levé ailleurs");
        }
        // La lunette, et « utiliser » (désamorcer se tient) : pressés, et tenus tant que le
        // doigt reste.
        for (q, a) in [
            (Bouton::Lunette, Action::FpsScope),
            (Bouton::Utiliser, Action::FpsUse),
        ] {
            let l = ou(&c, q);
            let s = t.image(&[doigt(2, FingerPhase::Down, l.0, l.1)], &c, 0.016);
            assert!(s.pressees.contains(&a) && s.tenues.contains(&a), "{q:?}");
            let s = t.image(&[], &c, 0.5);
            assert!(s.tenues.contains(&a) && !s.pressees.contains(&a), "{q:?}");
            let s = t.image(&[doigt(2, FingerPhase::Up, l.0, l.1)], &c, 0.016);
            assert!(!s.tenues.contains(&a), "{q:?}");
        }
        // Les scores : tenus comme Tab.
        let sc = ou(&c, Bouton::Scores);
        let s = t.image(&[doigt(3, FingerPhase::Down, sc.0, sc.1)], &c, 0.016);
        assert!(s.tab);
        let i = Tactile::entrees(&s, &Input::default(), &Bindings::default(), true, 0.0275);
        assert!(i.held(KeyCode::Tab));
        assert!(
            !t.image(&[doigt(3, FingerPhase::Up, sc.0, sc.1)], &c, 0.016)
                .tab
        );
        // Une tape dans le monde, un doigt posé longtemps : rien ne part.
        t.image(&[doigt(4, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        let s = t.image(&[doigt(4, FingerPhase::Up, 1500.0, 400.0)], &c, 0.016);
        assert_eq!((s.tape, s.appui), (None, None));
        t.image(&[doigt(5, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        for _ in 0..40 {
            let s = t.image(&[], &c, 0.016);
            assert!(s.appui.is_none() && s.tenues.is_empty());
        }
        // Puis il glisse : il vise (v513 : le joystick de droite, poussé vers la droite).
        let s = t.image(&[doigt(5, FingerPhase::Move, 1530.0, 400.0)], &c, 0.016);
        assert!(
            s.vue_deg.0 > 0.0 && s.vue_deg.1.abs() < 1e-3,
            "{:?}",
            s.vue_deg
        );
        // Une arme de la barre du FPS touchée : son action, même sans touche réglée.
        c.zones = vec![Zone {
            rect: [1000.0, 900.0, 100.0, 100.0],
            action: Action::FpsSmoke,
        }];
        let s = t.image(&[doigt(6, FingerPhase::Down, 1050.0, 950.0)], &c, 0.016);
        assert_eq!(s.pressees, vec![Action::FpsSmoke]);
        let mut keys = Bindings::default();
        assert!(
            keys.get(Action::FpsSmoke).is_none(),
            "pas de touche réglée pour la fumigène"
        );
        let (tenues, pressees) = s.actions(true);
        keys.set_direct(&tenues, &pressees);
        assert!(keys.pressed(&Input::default(), Action::FpsSmoke));
        keys.set_direct(&[], &[]);
        assert!(!keys.pressed(&Input::default(), Action::FpsSmoke));
    }

    /// (v491) Le micro : une tape l'ouvre (l'action « parler » est tenue), une tape le ferme.
    /// Le menu « … » : ses lignes font leur action et le referment ; un doigt ailleurs le
    /// referme sans rien faire ; le zoom et la liste des joueurs sont des bascules. (v495) Le
    /// micro et les lignes agissent au doigt levé sur eux (la règle des boutons du jeu).
    #[test]
    fn le_micro_bascule_et_le_menu_des_actions_rares() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        let m = ou(&c, Bouton::Micro);
        // (v495) La règle des boutons du jeu : rien au doigt posé, il s'ouvre au doigt levé.
        let s = t.image(&[doigt(1, FingerPhase::Down, m.0, m.1)], &c, 0.016);
        assert!(!s.tenues.contains(&Action::Talk), "rien au doigt posé");
        let s = t.image(&[doigt(1, FingerPhase::Up, m.0, m.1)], &c, 0.016);
        assert!(
            s.tenues.contains(&Action::Talk),
            "doigt levé dessus : le micro s'ouvre et reste ouvert"
        );
        assert!(t.image(&[], &c, 0.016).tenues.contains(&Action::Talk));
        t.image(&[doigt(1, FingerPhase::Down, m.0, m.1)], &c, 0.016);
        let s = t.image(&[doigt(1, FingerPhase::Up, m.0, m.1)], &c, 0.016);
        assert!(!s.tenues.contains(&Action::Talk));
        // Le menu « … ».
        let p = ou(&c, Bouton::Plus);
        let ouvre = |t: &mut Tactile| {
            t.image(&[doigt(2, FingerPhase::Down, p.0, p.1)], &c, 0.016);
            t.image(&[doigt(2, FingerPhase::Up, p.0, p.1)], &c, 0.016);
        };
        let milieu = |l: Ligne| {
            let r = lignes(&c).into_iter().find(|x| x.0 == l).unwrap().1;
            (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
        };
        ouvre(&mut t);
        assert!(t.plus);
        let (x, y) = milieu(Ligne::Une(Action::Pick));
        // (v495) La règle des boutons du jeu : l'action d'une ligne part au doigt levé sur elle.
        let s = t.image(&[doigt(3, FingerPhase::Down, x, y)], &c, 0.016);
        assert!(s.pressees.is_empty() && t.plus, "rien au doigt posé");
        let s = t.image(&[doigt(3, FingerPhase::Up, x, y)], &c, 0.016);
        assert_eq!(s.pressees, vec![Action::Pick]);
        assert!(!t.plus, "une ligne touchée referme le menu");
        // Posé sur une ligne, levé ailleurs : rien, et le menu se referme.
        ouvre(&mut t);
        t.image(&[doigt(3, FingerPhase::Down, x, y)], &c, 0.016);
        let s = t.image(&[doigt(3, FingerPhase::Up, 600.0, 600.0)], &c, 0.016);
        assert!(s.pressees.is_empty() && !t.plus, "levé ailleurs");
        // Un doigt ailleurs : refermé, et ni tape ni joystick.
        ouvre(&mut t);
        let s = t.image(&[doigt(4, FingerPhase::Down, 600.0, 600.0)], &c, 0.016);
        assert!(!t.plus && t.manche.is_none() && s.pressees.is_empty());
        t.image(&[doigt(4, FingerPhase::Up, 600.0, 600.0)], &c, 0.016);
        // Les bascules : le zoom tenu, la liste des joueurs (Tab) tenue.
        ouvre(&mut t);
        let (x, y) = milieu(Ligne::Zoom);
        t.image(&[doigt(5, FingerPhase::Down, x, y)], &c, 0.016);
        let s = t.image(&[doigt(5, FingerPhase::Up, x, y)], &c, 0.016);
        assert!(s.tenues.contains(&Action::Zoom));
        ouvre(&mut t);
        let (x, y) = milieu(Ligne::Joueurs);
        t.image(&[doigt(6, FingerPhase::Down, x, y)], &c, 0.016);
        let s = t.image(&[doigt(6, FingerPhase::Up, x, y)], &c, 0.016);
        assert!(s.tab && s.tenues.contains(&Action::Zoom));
        // Les lignes tiennent dans les bords sûrs, sous les deux rangées de boutons, sans se
        // recouvrir, et sont assez hautes (7 mm) ; quand une colonne ne suffit pas, une
        // seconde.
        for (cadre, combien) in [(cadre_essai(false), 7), (cadre_essai(true), 4)] {
            let l = lignes(&cadre);
            assert_eq!(l.len(), combien);
            let coin = coin_des_boutons(&cadre);
            for (i, (_, r)) in l.iter().enumerate() {
                assert!(r[0] >= cadre.bords[0] && r[0] + r[2] <= cadre.size.0 - cadre.bords[2]);
                assert!(r[1] >= coin[1] + coin[3] && r[1] + r[3] <= cadre.size.1 - cadre.bords[3]);
                assert!(r[3] / cadre.dp / 160.0 * 25.4 >= 6.9);
                for (_, z) in &l[i + 1..] {
                    let a_cote = r[0] + r[2] <= z[0] || z[0] + z[2] <= r[0];
                    let dessus = r[1] + r[3] <= z[1] || z[1] + z[3] <= r[1];
                    assert!(a_cote || dessus, "deux lignes se recouvrent");
                }
            }
        }
        // Un petit écran (un téléphone de 5 pouces) : tout tient encore.
        let mut petit = cadre_essai(false);
        petit.size = (1280.0, 720.0);
        petit.dp = 2.0;
        petit.bords = [0.0, 0.0, 0.0, 0.0];
        for (_, r) in lignes(&petit) {
            assert!(r[0] >= 0.0 && r[1] + r[3] <= petit.size.1);
        }
        // Le coin des petits boutons les contient tous.
        for cadre in [cadre_essai(false), cadre_essai(true)] {
            let coin = coin_des_boutons(&cadre);
            for (q, (x, y), r) in boutons(&cadre) {
                let haut = matches!(
                    q,
                    Bouton::Pause
                        | Bouton::Tchat
                        | Bouton::Infos
                        | Bouton::Micro
                        | Bouton::Plus
                        | Bouton::Scores
                        | Bouton::Ping
                        | Bouton::Sac
                        | Bouton::Camera
                );
                let dedans = x - r >= coin[0] - 0.5
                    && x + r <= coin[0] + coin[2] + 0.5
                    && y - r >= coin[1] - 0.5
                    && y + r <= coin[1] + coin[3] + 0.5;
                assert_eq!(haut, dedans, "{q:?}");
            }
        }
    }

    /// (v490) Le bouton ✕ : à la place du bouton pause, dans les bords sûrs ; un clic dessus
    /// compte, un clic ailleurs non.
    #[test]
    fn le_bouton_qui_ferme_est_a_la_place_de_la_pause() {
        let c = cadre_essai(false);
        let (centre, r) = fermer(&c);
        let pause = boutons(&c)
            .into_iter()
            .find(|b| b.0 == Bouton::Pause)
            .unwrap();
        assert_eq!((centre, r), (pause.1, pause.2));
        assert!(centre.0 + r <= c.size.0 - c.bords[2] && centre.1 - r >= c.bords[1]);
        assert!(sur_fermer(&c, centre));
        assert!(sur_fermer(&c, (centre.0 - r, centre.1)));
        assert!(!sur_fermer(&c, (centre.0 - 3.0 * r, centre.1)));
        assert!(!sur_fermer(&c, (c.size.0 / 2.0, c.size.1 / 2.0)));
    }

    /// Toucher une case de la barre d'objets la choisit, sans rien poser.
    #[test]
    fn toucher_une_case_de_la_barre_la_choisit() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        let s = t.image(
            &[doigt(1, FingerPhase::Down, 930.0 + 60.0 * 3.5, 970.0)],
            &c,
            0.016,
        );
        assert_eq!(s.case, Some(3));
        let s = t.image(
            &[doigt(1, FingerPhase::Up, 930.0 + 60.0 * 3.5, 970.0)],
            &c,
            0.016,
        );
        assert_eq!((s.case, s.tape), (None, None));
        // En FPS : pas de barre d'objets.
        let s = t.image(
            &[doigt(1, FingerPhase::Down, 1300.0, 970.0)],
            &cadre_essai(true),
            0.016,
        );
        assert_eq!(s.case, None);
    }

    /// La tape pose (« utiliser »), l'appui casse (« attaquer » tenu, pressé à sa première
    /// image).
    #[test]
    fn la_tape_utilise_et_l_appui_attaque() {
        let keys = Bindings::default();
        let tape = Sortie {
            tape: Some((1500.0, 400.0)),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&tape, &Input::default(), &keys, false, 0.0275);
        assert!(keys.pressed(&i, Action::Use) && !keys.held(&i, Action::Attack));
        let debut = Sortie {
            appui: Some((1500.0, 400.0)),
            appui_debut: true,
            ..Sortie::default()
        };
        let i = Tactile::entrees(&debut, &Input::default(), &keys, false, 0.0275);
        assert!(keys.pressed(&i, Action::Attack) && keys.held(&i, Action::Attack));
        let suite = Sortie {
            appui_debut: false,
            ..debut.clone()
        };
        let i = Tactile::entrees(&suite, &Input::default(), &keys, false, 0.0275);
        assert!(keys.held(&i, Action::Attack) && !keys.pressed(&i, Action::Attack));
        assert!(!keys.held(&i, Action::Use));
        // La vue : ajoutée à celle de la souris.
        let vue = Sortie {
            vue: (12.0, -5.0),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&vue, &Input::default(), &keys, false, 0.0275);
        assert_eq!(i.mouse_delta, (12.0, -5.0));
    }

    /// Le doigt au centre de l'écran vise droit devant ; à droite, plus à droite ; en haut,
    /// plus haut ; au bord, de la moitié de l'ouverture.
    #[test]
    fn le_doigt_vise_ce_qu_il_touche() {
        let size = (2400.0, 1080.0);
        // Le joueur regarde vers −Z (lacet 0, tangage 0).
        let avant = glam::Vec3::new(0.0, 0.0, -1.0);
        let (lacet, tangage) = visee((1200.0, 540.0), size, avant, 70.0);
        assert!(lacet.abs() < 1e-4 && tangage.abs() < 1e-4);
        let (lacet, _) = visee((1800.0, 540.0), size, avant, 70.0);
        assert!(
            lacet > 0.1,
            "à droite : le lacet augmente (comme `Player::rotate`)"
        );
        let (lacet, tangage) = visee((1200.0, 0.0), size, avant, 70.0);
        assert!(lacet.abs() < 1e-4);
        assert!(
            (tangage - 35f32.to_radians()).abs() < 1e-3,
            "en haut : la moitié de 70°"
        );
        // La direction retrouvée est bien celle du rayon (comme `Player::look_dir`).
        let (lacet, tangage) = visee((300.0, 900.0), size, avant, 70.0);
        let d = glam::Vec3::new(
            lacet.sin() * tangage.cos(),
            tangage.sin(),
            -lacet.cos() * tangage.cos(),
        );
        assert!(d.x < 0.0 && d.y < 0.0 && d.z < 0.0);
        // Joueur tourné d'un quart de tour (il regarde vers +X) : le centre vise +X.
        let (lacet, _) = visee((1200.0, 540.0), size, glam::Vec3::X, 70.0);
        assert!((lacet - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    }
}
