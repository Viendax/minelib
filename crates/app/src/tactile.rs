//! (v490) Les commandes tactiles en jeu (téléphone, tablette), telles que Viendax les a
//! demandées le 12 décembre : « il manque 2 joysticks visuels transparents ; voir comment
//! mettre en place le jump et le sneak de la manière la plus intuitive possible pour le
//! joueur ; un bouton pause, celui du tchat, un bouton info (F3), un bouton pour changer de
//! caméra (F5 en build, sinon pas de bouton pour ça), un bouton menu d'achat en FPS quand on
//! peut acheter » ; et, en construction : « si on touche nettement un endroit où on peut poser
//! un bloc, pose le bloc ; si on appuie un peu nettement puis qu'on reste sur la hitbox du
//! bloc, ça commence à casser ; si je reste appuyé, ça commence directement à casser le bloc
//! suivant sans attendre ».
//!
//! La plateforme donne les doigts tels quels (`Input::fingers`) ; ce module en fait ce que le
//! jeu lit déjà : des touches tenues (celles réglées dans les commandes), la rotation de la vue,
//! les clics « utiliser » et « attaquer », et l'endroit de l'écran visé par le doigt (le bloc
//! posé ou cassé est celui qu'on touche, pas celui du centre de l'écran). Rien d'autre ne
//! change dans le jeu : une manette ou un clavier branchés au téléphone continuent de jouer
//! comme sur PC.
//!
//! Les gestes :
//! - moitié gauche : le joystick apparaît sous le pouce, là où il se pose ;
//! - moitié droite, glisser : tourner la vue ;
//! - moitié droite, une tape nette (brève, sans glisser) : poser ou utiliser à l'endroit
//!   touché (en FPS : tirer) ;
//! - moitié droite, rester appuyé sans glisser : casser le bloc touché, puis le suivant tant
//!   que le doigt reste posé ; le doigt peut alors se promener sur les blocs à casser sans que
//!   la vue tourne (en FPS : tirer tant que le doigt reste) ;
//! - « sauter » : tenu, on saute ; deux tapes, on vole (comme deux fois Espace) ; en vol, on
//!   monte ;
//! - « s'accroupir » : une tape accroupit, une tape relève (un pouce ne peut pas rester dessus
//!   en bougeant et en regardant) ; en vol, tenu, on descend.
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
/// Rester appuyé tant de secondes sans glisser : on casse (ou on tire sans arrêt).
const APPUI_S: f32 = 0.28;
/// Rayon du joystick (dp) : le pouce poussé jusque-là avance à fond.
const MANCHE_DP: f32 = 56.0;
/// En deçà de cette part du rayon, le joystick ne commande rien.
const MANCHE_MORT: f32 = 0.22;
/// Rayon des deux gros boutons (sauter, s'accroupir) et des petits (pause, tchat, infos,
/// caméra, sac), en dp. 30 dp de rayon : 9,5 mm de large.
const GROS_DP: f32 = 30.0;
const PETIT_DP: f32 = 22.0;
/// Écart entre deux boutons, et marge aux bords sûrs de l'écran (dp).
const ECART_DP: f32 = 12.0;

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
}

/// Ce que le jeu dit aux commandes à chaque image.
#[derive(Clone, Copy, Debug, PartialEq)]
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
}

/// Ce que les doigts demandent pour cette image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sortie {
    /// Le joystick : à droite (−1 à 1), en avant (−1 à 1).
    pub marche: (f32, f32),
    /// Rotation de la vue (pixels de glissé, comme ceux d'une souris).
    pub vue: (f32, f32),
    /// Une tape nette, ici (pixels) : poser ou utiliser à cet endroit (FPS : un tir).
    pub tape: Option<(f32, f32)>,
    /// Le doigt reste appuyé ici : casser à cet endroit (FPS : tirer sans arrêt).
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
    /// Il est resté sans glisser : il casse (FPS : il tire).
    Appuie,
}

/// Les commandes tactiles d'une partie.
#[derive(Default)]
pub struct Tactile {
    /// Le pouce du joystick : doigt, où il s'est posé, où il est.
    manche: Option<(u64, (f32, f32), (f32, f32))>,
    pouce: Option<Pouce>,
    /// Doigts posés sur un bouton.
    tenus: Vec<(u64, Bouton)>,
    /// Accroupi (bascule).
    accroupi: bool,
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

    /// Un doigt est-il posé (joystick, vue, bouton) ?
    pub fn tenu(&self) -> bool {
        self.manche.is_some() || self.pouce.is_some() || !self.tenus.is_empty()
    }

    /// Le joueur joue autrement (clavier, souris, manette) : les commandes ne se dessinent
    /// plus, jusqu'au prochain doigt posé.
    pub fn cache(&mut self) {
        self.vu = false;
        self.accroupi = false;
    }

    /// Plus aucun doigt ne commande (un menu s'ouvre, la partie est quittée) ; la bascule
    /// « accroupi » est gardée.
    pub fn lache(&mut self) {
        self.manche = None;
        self.pouce = None;
        self.tenus.clear();
    }

    /// Les doigts de cette image (`doigts` : dans l'ordre où ils sont arrivés) deviennent ce
    /// que le jeu doit faire.
    pub fn image(&mut self, doigts: &[Finger], c: &Cadre, dt: f32) -> Sortie {
        let mut s = Sortie::default();
        let boutons = boutons(c);
        let tape_px = TAPE_DP * c.dp;
        for d in doigts {
            match d.phase {
                FingerPhase::Down => {
                    self.vu = true;
                    if let Some(b) = bouton_sous(&boutons, d.pos, c.dp) {
                        self.tenus.retain(|t| t.0 != d.id);
                        self.tenus.push((d.id, b));
                        match b {
                            Bouton::Saut => s.saut_presse = true,
                            Bouton::Accroupi => {
                                if !c.vol {
                                    self.accroupi = !self.accroupi;
                                }
                                s.accroupi_presse = c.vol || self.accroupi;
                            }
                            autre => s.boutons.push(autre),
                        }
                    } else if let Some(i) = case_sous(c, d.pos) {
                        s.case = Some(i);
                    } else if d.pos.0 < c.size.0 / 2.0 {
                        if self.manche.is_none() {
                            self.manche = Some((d.id, d.pos, d.pos));
                        }
                    } else if self.pouce.is_none() {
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
                    if let Some(p) = &mut self.pouce {
                        if p.id == d.id {
                            let pas = (d.pos.0 - p.pos.0, d.pos.1 - p.pos.1);
                            p.pos = d.pos;
                            match p.etat {
                                Etat::Indecis => {
                                    let (dx, dy) = (d.pos.0 - p.depart.0, d.pos.1 - p.depart.1);
                                    if dx.hypot(dy) > tape_px {
                                        // (La vue part d'ici : le tremblement d'avant n'est
                                        // pas rattrapé d'un coup.)
                                        p.etat = Etat::Regarde;
                                    }
                                }
                                Etat::Regarde => {
                                    s.vue.0 += pas.0;
                                    s.vue.1 += pas.1;
                                }
                                Etat::Appuie => {}
                            }
                        }
                    }
                }
                FingerPhase::Up | FingerPhase::Cancel => {
                    self.tenus.retain(|t| t.0 != d.id);
                    if self.manche.is_some_and(|m| m.0 == d.id) {
                        self.manche = None;
                    }
                    if let Some(p) = self.pouce {
                        if p.id == d.id {
                            if d.phase == FingerPhase::Up
                                && p.etat == Etat::Indecis
                                && p.age <= TAPE_S
                            {
                                s.tape = Some(p.depart);
                            }
                            self.pouce = None;
                        }
                    }
                }
            }
        }
        // Le temps passe pour le pouce posé : resté sans glisser, il appuie.
        if let Some(p) = &mut self.pouce {
            p.age += dt;
            if p.etat == Etat::Indecis && p.age >= APPUI_S {
                p.etat = Etat::Appuie;
                s.appui_debut = true;
            }
            if p.etat == Etat::Appuie {
                s.appui = Some(p.pos);
            }
        }
        if let Some((_, o, p)) = self.manche {
            s.marche = manche(p.0 - o.0, p.1 - o.1, MANCHE_DP * c.dp);
        }
        let tenu = |b: Bouton| self.tenus.iter().any(|t| t.1 == b);
        s.saut = tenu(Bouton::Saut) || s.saut_presse;
        // À terre, la bascule ; en vol, le bouton tenu (descendre), et la bascule tombe.
        if c.vol {
            self.accroupi = false;
            s.accroupi = tenu(Bouton::Accroupi);
        } else {
            s.accroupi = self.accroupi;
        }
        s
    }

    /// Les entrées du jeu pour cette image : celles de `input` (clavier, souris, manette),
    /// plus ce que demandent les doigts, par les touches réglées dans les commandes.
    pub fn entrees(s: &Sortie, input: &Input, keys: &Bindings, fps: bool) -> Input {
        let mut i = input.clone();
        let mut tenir = |a: Action, presse: bool| match keys.get(a) {
            Some(Bind::Key(k)) => i.hold(k, presse),
            Some(Bind::Mouse(b)) => i.hold_mouse(b, presse),
            None => {}
        };
        let (avant, arriere, gauche, droite, saut, bas, feu) = if fps {
            (
                Action::FpsForward,
                Action::FpsBack,
                Action::FpsLeft,
                Action::FpsRight,
                Action::FpsJump,
                Action::FpsDuck,
                Action::FpsFire,
            )
        } else {
            (
                Action::Forward,
                Action::Back,
                Action::Left,
                Action::Right,
                Action::Jump,
                Action::Sneak,
                Action::Attack,
            )
        };
        // Le joystick : chaque côté poussé de plus de 38 % tient sa touche (huit directions).
        let (x, y) = s.marche;
        for (a, v) in [(avant, y), (arriere, -y), (droite, x), (gauche, -x)] {
            if v > 0.38 {
                tenir(a, false);
            }
        }
        if s.saut {
            tenir(saut, s.saut_presse);
        }
        if s.accroupi {
            tenir(bas, s.accroupi_presse);
        }
        // L'appui casse (ou tire) ; la tape pose ou utilise (FPS : un tir).
        if s.appui.is_some() {
            tenir(feu, s.appui_debut);
        }
        if s.tape.is_some() {
            tenir(if fps { feu } else { Action::Use }, true);
        }
        for b in &s.boutons {
            match b {
                Bouton::Pause => i.hold(KeyCode::Escape, true),
                Bouton::Tchat => {
                    let a = if fps { Action::FpsChat } else { Action::Chat };
                    match keys.get(a) {
                        Some(Bind::Key(k)) => i.hold(k, true),
                        Some(Bind::Mouse(m)) => i.hold_mouse(m, true),
                        None => {}
                    }
                }
                Bouton::Infos => press(&mut i, keys, Action::Debug),
                Bouton::Camera => press(&mut i, keys, Action::Perspective),
                Bouton::Achat => press(&mut i, keys, Action::FpsBuy),
                Bouton::Sac => press(&mut i, keys, Action::Inventory),
                Bouton::Saut | Bouton::Accroupi => {}
            }
        }
        i.mouse_delta.0 += s.vue.0 as f64;
        i.mouse_delta.1 += s.vue.1 as f64;
        i
    }

    /// Dessine les commandes : les deux joysticks (là où sont les pouces, ou à leur place de
    /// repos), et les boutons. Transparents : le jeu se voit à travers.
    pub fn dessine(&self, ui: &mut Ui, c: &Cadre) {
        if !self.vu {
            return;
        }
        let dp = c.dp;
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
        // Celui de droite, le même en plus discret : il suit le pouce qui regarde (plus vif
        // quand il appuie pour casser) ; au repos, à sa place, entre le milieu de l'écran et
        // les boutons, à la hauteur de celui de gauche.
        let repos_droit = (c.size.0 * 0.66, repos.1);
        match self.pouce {
            Some(p) => {
                let vif = if p.etat == Etat::Appuie { 0.55 } else { 0.34 };
                anneau(ui, p.pos, r, 2.5 * dp, [1.0, 1.0, 1.0, vif]);
                disque(ui, p.pos, 24.0 * dp, [1.0, 1.0, 1.0, vif * 0.7]);
            }
            None => {
                anneau(ui, repos_droit, r, 2.5 * dp, [1.0, 1.0, 1.0, 0.16]);
                disque(ui, repos_droit, 24.0 * dp, [1.0, 1.0, 1.0, 0.14]);
            }
        }
        for (b, (cx, cy), rayon) in boutons(c) {
            let tenu = self.tenus.iter().any(|t| t.1 == b)
                || (b == Bouton::Accroupi && self.accroupi && !c.vol);
            let a = if tenu { 1.7 } else { 1.0 };
            disque(ui, (cx, cy), rayon, [0.0, 0.0, 0.0, 0.22 * a]);
            anneau(ui, (cx, cy), rayon, 2.0 * dp, [1.0, 1.0, 1.0, 0.30 * a]);
            icone(
                ui,
                b,
                (cx, cy),
                rayon,
                [1.0, 1.0, 1.0, (0.62 * a).min(1.0)],
                dp,
            );
        }
    }
}

/// Presse (pour cette image) la touche réglée pour `a`.
fn press(i: &mut Input, keys: &Bindings, a: Action) {
    match keys.get(a) {
        Some(Bind::Key(k)) => i.hold(k, true),
        Some(Bind::Mouse(m)) => i.hold_mouse(m, true),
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
/// seulement ceux qui servent (caméra en construction, achat en FPS quand on peut acheter).
pub fn boutons(c: &Cadre) -> Vec<(Bouton, (f32, f32), f32)> {
    let dp = c.dp;
    let (gros, petit, ecart) = (GROS_DP * dp, PETIT_DP * dp, ECART_DP * dp);
    let x1 = c.size.0 - c.bords[2] - ecart;
    let y0 = c.bords[1] + ecart;
    let y1 = c.size.1 - c.bords[3] - ecart;
    let mut v = Vec::with_capacity(8);
    // En bas à droite, sous le pouce droit : sauter au coin, s'accroupir à sa gauche, un peu
    // plus bas (l'arc que fait le pouce). En FPS, plus haut : les munitions sont écrites dans
    // ce coin.
    let y1 = if c.fps { y1 - 34.0 * dp } else { y1 };
    let saut = (x1 - gros, y1 - gros - 34.0 * dp);
    v.push((Bouton::Saut, saut, gros));
    v.push((
        Bouton::Accroupi,
        (saut.0 - 2.0 * gros - ecart, y1 - gros),
        gros,
    ));
    if c.fps && c.achat {
        v.push((Bouton::Achat, (saut.0, saut.1 - 2.0 * gros - ecart), gros));
    }
    // En haut à droite, de droite à gauche : pause, tchat, infos, caméra ou sac.
    let mut x = x1 - petit;
    let mut haut = |b: Bouton| {
        v.push((b, (x, y0 + petit), petit));
        x -= 2.0 * petit + ecart;
    };
    haut(Bouton::Pause);
    haut(Bouton::Tchat);
    haut(Bouton::Infos);
    if !c.fps {
        haut(Bouton::Camera);
        haut(Bouton::Sac);
    }
    v
}

/// (v490) Le bouton ✕ qui ferme ce qui est ouvert par-dessus le jeu (inventaire, coffre, tchat,
/// menu d'achat) : au clavier c'est E ou Échap, au doigt il n'y avait
/// rien, et le bouton « sac » enfermait le joueur dans l'inventaire. À la place du bouton
/// pause (en haut à droite, dans les bords sûrs) : son centre et son rayon, en pixels.
pub fn fermer(c: &Cadre) -> ((f32, f32), f32) {
    let (petit, ecart) = (PETIT_DP * c.dp, ECART_DP * c.dp);
    let x1 = c.size.0 - c.bords[2] - ecart;
    let y0 = c.bords[1] + ecart;
    ((x1 - petit, y0 + petit), petit)
}

/// (v490) Le doigt (ou le clic) `pos` est-il sur le bouton ✕ ?
pub fn sur_fermer(c: &Cadre, pos: (f32, f32)) -> bool {
    let (centre, r) = fermer(c);
    (pos.0 - centre.0).hypot(pos.1 - centre.1) <= r + 6.0 * c.dp
}

/// (v490) Dessine le bouton ✕ (voir `fermer`).
pub fn dessine_fermer(ui: &mut Ui, c: &Cadre) {
    let (centre, r) = fermer(c);
    let dp = c.dp;
    disque(ui, centre, r, [0.0, 0.0, 0.0, 0.45]);
    anneau(ui, centre, r, 2.0 * dp, [1.0, 1.0, 1.0, 0.55]);
    let (u, t) = (r * 0.36, (2.6 * dp).max(1.5));
    let blanc = [1.0, 1.0, 1.0, 0.9];
    ui.line(
        centre.0 - u,
        centre.1 - u,
        centre.0 + u,
        centre.1 + u,
        t,
        blanc,
    );
    ui.line(
        centre.0 - u,
        centre.1 + u,
        centre.0 + u,
        centre.1 - u,
        t,
        blanc,
    );
}

/// Le bouton sous le doigt (avec 6 dp de marge autour : un pouce est large).
fn bouton_sous(boutons: &[(Bouton, (f32, f32), f32)], pos: (f32, f32), dp: f32) -> Option<Bouton> {
    boutons
        .iter()
        .find(|(_, c, r)| (pos.0 - c.0).hypot(pos.1 - c.1) <= r + 6.0 * dp)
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
fn disque(ui: &mut Ui, c: (f32, f32), r: f32, couleur: [f32; 4]) {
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
fn anneau(ui: &mut Ui, c: (f32, f32), r: f32, e: f32, couleur: [f32; 4]) {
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
        // Un panier : le « $ » des jeux de tir, en traits.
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
        }
    }

    fn doigt(id: u64, phase: FingerPhase, x: f32, y: f32) -> Finger {
        Finger {
            id,
            phase,
            pos: (x, y),
        }
    }

    /// « Si on touche nettement un endroit où on peut poser un bloc, pose le bloc » : une tape
    /// brève et sans glissé, à droite, pose là où le doigt a touché ; la vue ne tourne pas.
    #[test]
    fn une_tape_nette_pose_la_ou_le_doigt_touche() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        let s = t.image(&[doigt(1, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        assert_eq!((s.tape, s.appui, s.vue), (None, None, (0.0, 0.0)));
        // Le doigt tremble de quelques pixels, puis se lève 0,1 s après.
        let s = t.image(&[doigt(1, FingerPhase::Move, 1504.0, 397.0)], &c, 0.08);
        assert_eq!(
            (s.tape, s.vue),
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
            (s.appui, s.appui_debut, s.vue),
            (Some((1560.0, 430.0)), false, (0.0, 0.0))
        );
        let s = t.image(&[doigt(1, FingerPhase::Up, 1560.0, 430.0)], &c, 0.016);
        assert_eq!(
            (s.appui, s.tape),
            (None, None),
            "lever le doigt ne pose rien"
        );
    }

    /// Glisser tourne la vue, du glissé du doigt, et ne pose ni ne casse rien, même si le
    /// doigt s'arrête ensuite longtemps.
    #[test]
    fn glisser_tourne_la_vue_sans_rien_poser_ni_casser() {
        let c = cadre_essai(false);
        let mut t = Tactile::default();
        t.image(&[doigt(1, FingerPhase::Down, 1500.0, 400.0)], &c, 0.016);
        // Il part vite : au-delà du seuil d'une tape, il regarde.
        let s = t.image(&[doigt(1, FingerPhase::Move, 1560.0, 400.0)], &c, 0.016);
        assert_eq!(
            s.vue,
            (0.0, 0.0),
            "le pas qui passe le seuil n'est pas rattrapé"
        );
        let s = t.image(&[doigt(1, FingerPhase::Move, 1600.0, 380.0)], &c, 0.016);
        assert_eq!(s.vue, (40.0, -20.0));
        for _ in 0..60 {
            let s = t.image(&[], &c, 0.016);
            assert_eq!((s.appui, s.tape, s.vue), (None, None, (0.0, 0.0)));
        }
        let s = t.image(&[doigt(1, FingerPhase::Up, 1600.0, 380.0)], &c, 0.016);
        assert_eq!((s.appui, s.tape), (None, None));
    }

    /// Le joystick de gauche apparaît où le pouce se pose ; poussé, il donne la direction ; au
    /// centre, rien ; l'autre pouce regarde pendant ce temps.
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
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 500.0 + 3.0 * r, 700.0)],
            &c,
            0.016,
        );
        assert!(
            (s.marche.0 - 1.0).abs() < 1e-3,
            "plus loin que le bord : à fond, pas plus"
        );
        let s = t.image(
            &[doigt(1, FingerPhase::Move, 500.0 + r * 0.1, 700.0)],
            &c,
            0.016,
        );
        assert_eq!(s.marche, (0.0, 0.0), "près du centre : rien");
        // L'autre pouce glisse à droite : la vue tourne, la marche continue.
        t.image(&[doigt(1, FingerPhase::Move, 500.0, 700.0 - r)], &c, 0.016);
        t.image(&[doigt(2, FingerPhase::Down, 1700.0, 500.0)], &c, 0.016);
        t.image(&[doigt(2, FingerPhase::Move, 1760.0, 500.0)], &c, 0.016);
        let s = t.image(&[doigt(2, FingerPhase::Move, 1790.0, 500.0)], &c, 0.016);
        assert_eq!(s.vue, (30.0, 0.0));
        assert!(s.marche.1 > 0.99);
        // Le pouce gauche se lève : on s'arrête.
        let s = t.image(&[doigt(1, FingerPhase::Up, 500.0, 600.0)], &c, 0.016);
        assert_eq!(s.marche, (0.0, 0.0));
        // Les touches : avancer tenu, par la touche réglée.
        let keys = Bindings::default();
        let s = Sortie {
            marche: (0.0, 1.0),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, false);
        assert!(keys.held(&i, Action::Forward) && !keys.held(&i, Action::Back));
        assert!(!keys.held(&i, Action::Left) && !keys.held(&i, Action::Right));
        // En diagonale : deux touches.
        let s = Sortie {
            marche: (0.7, 0.7),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, true);
        assert!(keys.held(&i, Action::FpsForward) && keys.held(&i, Action::FpsRight));
    }

    /// Sauter : tenu tant que le doigt est dessus, pressé une fois ; s'accroupir : une tape
    /// accroupit, une tape relève ; en vol, c'est le bouton tenu qui descend.
    #[test]
    fn sauter_se_tient_et_s_accroupir_bascule() {
        let mut c = cadre_essai(false);
        let b = boutons(&c);
        let ou =
            |b: &[(Bouton, (f32, f32), f32)], q: Bouton| b.iter().find(|x| x.0 == q).unwrap().1;
        let (saut, bas) = (ou(&b, Bouton::Saut), ou(&b, Bouton::Accroupi));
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
        let i = Tactile::entrees(&s, &Input::default(), &keys, false);
        assert!(keys.pressed(&i, Action::Jump) && keys.held(&i, Action::Sneak));
        assert!(!keys.pressed(&i, Action::Sneak));
    }

    /// Les boutons demandés : pause, tchat, infos partout ; caméra (et sac) en construction
    /// seulement ; achat en FPS seulement quand on peut acheter. Tous dans les bords sûrs,
    /// assez grands, sans se toucher ; chacun presse la touche réglée pour lui.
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
        assert!(!noms(&fps).contains(&Bouton::Achat) && !noms(&build).contains(&Bouton::Achat));
        fps.achat = true;
        assert!(
            noms(&fps).contains(&Bouton::Achat),
            "achat : en FPS, quand on peut acheter"
        );
        for c in [build, fps] {
            let b = boutons(&c);
            for (q, (x, y), r) in &b {
                // 9 mm au moins pour les gros (160 dp par pouce), 6,5 pour les petits.
                let mm = 2.0 * r / c.dp / 160.0 * 25.4;
                let mini = if matches!(q, Bouton::Saut | Bouton::Accroupi | Bouton::Achat) {
                    9.0
                } else {
                    6.5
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
                assert!(
                    *x > c.size.0 / 2.0,
                    "{q:?} : à droite (la gauche est au joystick)"
                );
            }
            for (i, a) in b.iter().enumerate() {
                for z in &b[i + 1..] {
                    let d = (a.1 .0 - z.1 .0).hypot(a.1 .1 - z.1 .1);
                    assert!(d >= a.2 + z.2 + 2.0 * c.dp, "{:?} touche {:?}", a.0, z.0);
                }
            }
        }
        // Chaque bouton presse la touche réglée.
        let keys = Bindings::default();
        let build = cadre_essai(false);
        let mut t = Tactile::default();
        for (q, a) in [
            (Bouton::Infos, Action::Debug),
            (Bouton::Camera, Action::Perspective),
            (Bouton::Sac, Action::Inventory),
            (Bouton::Tchat, Action::Chat),
        ] {
            let (x, y) = boutons(&build).iter().find(|b| b.0 == q).unwrap().1;
            let s = t.image(&[doigt(9, FingerPhase::Down, x, y)], &build, 0.016);
            assert_eq!(s.boutons, vec![q]);
            let i = Tactile::entrees(&s, &Input::default(), &keys, false);
            assert!(keys.pressed(&i, a), "{q:?}");
            let s = t.image(&[doigt(9, FingerPhase::Up, x, y)], &build, 0.016);
            assert!(s.boutons.is_empty() && s.tape.is_none());
        }
        let s = Sortie {
            boutons: vec![Bouton::Pause, Bouton::Achat],
            ..Sortie::default()
        };
        let i = Tactile::entrees(&s, &Input::default(), &keys, true);
        assert!(i.pressed(KeyCode::Escape) && keys.pressed(&i, Action::FpsBuy));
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
        // En FPS : pas de barre.
        let s = t.image(
            &[doigt(1, FingerPhase::Down, 1300.0, 970.0)],
            &cadre_essai(true),
            0.016,
        );
        assert_eq!(s.case, None);
    }

    /// La tape pose (« utiliser »), l'appui casse (« attaquer » tenu, pressé à sa première
    /// image) ; en FPS, la tape tire un coup et l'appui tire sans arrêt.
    #[test]
    fn la_tape_utilise_et_l_appui_attaque() {
        let keys = Bindings::default();
        let tape = Sortie {
            tape: Some((1500.0, 400.0)),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&tape, &Input::default(), &keys, false);
        assert!(keys.pressed(&i, Action::Use) && !keys.held(&i, Action::Attack));
        let i = Tactile::entrees(&tape, &Input::default(), &keys, true);
        assert!(keys.pressed(&i, Action::FpsFire));
        let debut = Sortie {
            appui: Some((1500.0, 400.0)),
            appui_debut: true,
            ..Sortie::default()
        };
        let i = Tactile::entrees(&debut, &Input::default(), &keys, false);
        assert!(keys.pressed(&i, Action::Attack) && keys.held(&i, Action::Attack));
        let suite = Sortie {
            appui_debut: false,
            ..debut.clone()
        };
        let i = Tactile::entrees(&suite, &Input::default(), &keys, false);
        assert!(keys.held(&i, Action::Attack) && !keys.pressed(&i, Action::Attack));
        assert!(!keys.held(&i, Action::Use));
        // La vue : ajoutée à celle de la souris.
        let vue = Sortie {
            vue: (12.0, -5.0),
            ..Sortie::default()
        };
        let i = Tactile::entrees(&vue, &Input::default(), &keys, false);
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
