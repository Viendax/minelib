//! (v499) Les manettes. « La compatibilité manette et tactile doit être la même et être dispo
//! aussi sur PC » ; « pense bien le gameplay sur manette comme je l'ai bien pensé avec toi sur
//! PC et mobile » (Viendax, 12 décembre).
//!
//! La plateforme donne l'état de la manette dont on se sert, tel quel, à chaque image
//! (`Input::pad`) : ses deux sticks, ses deux gâchettes, ses boutons tenus et pressés. Ce qu'ils
//! font dans le jeu (construction, FPS, menus) est décidé par le jeu (`minelib::manette`), comme
//! pour les doigts.
//!
//! Sur Windows et sur Mac : gilrs (les manettes Xbox, PlayStation, Switch et les autres, avec
//! leurs boutons rangés à la même place). (v502) Sur Android : ce que donne Android, gardé par
//! winit (retouché pour ça : vendor/winit/MINELIB.md). Sur Linux et iPhone : pas encore (aucune
//! manette n'est vue).

/// Un bouton de manette, nommé comme sur une Xbox (PlayStation : A = ✕, B = ○, X = □, Y = △,
/// LB/RB = L1/R1, LT/RT = L2/R2, Menu = Options, Vue = Create).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PadButton {
    A,
    B,
    X,
    Y,
    LB,
    RB,
    /// Les gâchettes, comme boutons : enfoncées de plus de la moitié.
    LT,
    RT,
    /// Appuyer sur le stick gauche, sur le droit.
    L3,
    R3,
    Menu,
    Vue,
    Haut,
    Bas,
    Gauche,
    Droite,
}

impl PadButton {
    pub const ALL: [PadButton; 16] = [
        PadButton::A,
        PadButton::B,
        PadButton::X,
        PadButton::Y,
        PadButton::LB,
        PadButton::RB,
        PadButton::LT,
        PadButton::RT,
        PadButton::L3,
        PadButton::R3,
        PadButton::Menu,
        PadButton::Vue,
        PadButton::Haut,
        PadButton::Bas,
        PadButton::Gauche,
        PadButton::Droite,
    ];

    fn bit(self) -> u16 {
        1 << (self as u8)
    }

    /// Le nom du bouton sur une manette de cette famille, tel qu'il est écrit dessus (les aides
    /// en jeu, les réglages) : notre « A » (le bouton du bas) est « Croix » sur une PlayStation
    /// et « B » sur une Switch.
    pub fn label(self, kind: PadKind) -> &'static str {
        use PadButton::*;
        match (self, kind) {
            (Haut, _) => "flèche haut",
            (Bas, _) => "flèche bas",
            (Gauche, _) => "flèche gauche",
            (Droite, _) => "flèche droite",
            (A, PadKind::Xbox) => "A",
            (B, PadKind::Xbox) => "B",
            (X, PadKind::Xbox) => "X",
            (Y, PadKind::Xbox) => "Y",
            (LB, PadKind::Xbox) => "LB",
            (RB, PadKind::Xbox) => "RB",
            (LT, PadKind::Xbox) => "LT",
            (RT, PadKind::Xbox) => "RT",
            (Menu, PadKind::Xbox) => "Menu",
            (Vue, PadKind::Xbox) => "Vue",
            (A, PadKind::PlayStation) => "Croix",
            (B, PadKind::PlayStation) => "Rond",
            (X, PadKind::PlayStation) => "Carré",
            (Y, PadKind::PlayStation) => "Triangle",
            (LB, PadKind::PlayStation) => "L1",
            (RB, PadKind::PlayStation) => "R1",
            (LT, PadKind::PlayStation) => "L2",
            (RT, PadKind::PlayStation) => "R2",
            (L3, PadKind::PlayStation) => "L3",
            (R3, PadKind::PlayStation) => "R3",
            (Menu, PadKind::PlayStation) => "Options",
            (Vue, PadKind::PlayStation) => "Créer",
            (A, PadKind::Switch) => "B",
            (B, PadKind::Switch) => "A",
            (X, PadKind::Switch) => "Y",
            (Y, PadKind::Switch) => "X",
            (LB, PadKind::Switch) => "L",
            (RB, PadKind::Switch) => "R",
            (LT, PadKind::Switch) => "ZL",
            (RT, PadKind::Switch) => "ZR",
            (Menu, PadKind::Switch) => "+",
            (Vue, PadKind::Switch) => "-",
            (L3, _) => "clic stick G",
            (R3, _) => "clic stick D",
        }
    }

    /// Son nom dans `MINELIB_MANETTE` (essais).
    fn jeton(self) -> &'static str {
        use PadButton::*;
        match self {
            A => "a",
            B => "b",
            X => "x",
            Y => "y",
            LB => "lb",
            RB => "rb",
            LT => "lt",
            RT => "rt",
            L3 => "l3",
            R3 => "r3",
            Menu => "menu",
            Vue => "vue",
            Haut => "haut",
            Bas => "bas",
            Gauche => "gauche",
            Droite => "droite",
        }
    }
}

/// La famille de la manette : les dessins de ses boutons ne sont pas les mêmes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadKind {
    #[default]
    Xbox,
    PlayStation,
    Switch,
}

impl PadKind {
    /// Le nom de la famille (réglages).
    pub fn label(self) -> &'static str {
        match self {
            PadKind::Xbox => "Xbox",
            PadKind::PlayStation => "PlayStation",
            PadKind::Switch => "Switch",
        }
    }

    /// D'après le fabricant (USB) et le nom que la manette donne.
    pub fn guess(vendor: Option<u16>, name: &str) -> PadKind {
        let n = name.to_lowercase();
        let a = |mots: &[&str]| mots.iter().any(|m| n.contains(m));
        if vendor == Some(0x045E) || a(&["xbox", "xinput"]) {
            PadKind::Xbox
        } else if vendor == Some(0x054C)
            || a(&["dualsense", "dualshock", "playstation", "ps4", "ps5"])
            // (Une DualShock 4 ne dit que « Wireless Controller ».)
            || n.trim() == "wireless controller"
        {
            PadKind::PlayStation
        } else if vendor == Some(0x057E) || a(&["nintendo", "switch", "joy-con", "pro controller"])
        {
            PadKind::Switch
        } else {
            PadKind::Xbox
        }
    }
}

/// Une gâchette compte comme un bouton au-delà de cet enfoncement (0 à 1).
pub const TRIGGER_PRESS: f32 = 0.5;

/// L'état d'une manette à cette image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pad {
    /// Le stick gauche : à droite (−1 à 1), vers le haut (−1 à 1).
    pub left: (f32, f32),
    /// Le stick droit.
    pub right: (f32, f32),
    /// Les gâchettes, de 0 à 1.
    pub lt: f32,
    pub rt: f32,
    held: u16,
    pressed: u16,
    pub kind: PadKind,
    /// Le nom qu'elle donne (journal, réglages).
    pub name: String,
}

impl Pad {
    pub fn held(&self, b: PadButton) -> bool {
        self.held & b.bit() != 0
    }

    /// Pressé à cette image (pas à la précédente).
    pub fn pressed(&self, b: PadButton) -> bool {
        self.pressed & b.bit() != 0
    }

    /// Le bouton `b` est enfoncé (`down`) ou relâché ; un bouton qui s'enfonce est « pressé »
    /// pour cette image.
    pub fn set(&mut self, b: PadButton, down: bool) {
        if down {
            if !self.held(b) {
                self.pressed |= b.bit();
            }
            self.held |= b.bit();
        } else {
            self.held &= !b.bit();
        }
    }

    /// Les gâchettes (0 à 1) : leurs valeurs, et leurs boutons `LT` et `RT`.
    pub fn set_triggers(&mut self, lt: f32, rt: f32) {
        self.lt = lt.clamp(0.0, 1.0);
        self.rt = rt.clamp(0.0, 1.0);
        self.set(PadButton::LT, self.lt > TRIGGER_PRESS);
        self.set(PadButton::RT, self.rt > TRIGGER_PRESS);
    }

    /// Fin de l'image : plus rien n'est « pressé ».
    pub fn end_frame(&mut self) {
        self.pressed = 0;
    }

    /// La même manette, au repos : rien d'enfoncé, sticks au milieu.
    pub fn rest(&self) -> Pad {
        Pad {
            kind: self.kind,
            name: self.name.clone(),
            ..Pad::default()
        }
    }

    /// (v520) La même manette, ses boutons changés de place : ce que fait le bouton `b` sous le
    /// doigt est ce que faisait `vers(b)` (les boutons réglés dans les commandes). Les sticks et
    /// les valeurs des gâchettes ne bougent pas. `vers` doit envoyer chaque bouton sur un autre.
    pub fn remapped(&self, vers: impl Fn(PadButton) -> PadButton) -> Pad {
        let mut p = self.clone();
        p.held = 0;
        p.pressed = 0;
        for b in PadButton::ALL {
            let l = vers(b);
            if self.held(b) {
                p.held |= l.bit();
            }
            if self.pressed(b) {
                p.pressed |= l.bit();
            }
        }
        p
    }

    /// (v520) Le premier bouton pressé à cette image, s'il y en a un.
    pub fn first_pressed(&self) -> Option<PadButton> {
        PadButton::ALL.into_iter().find(|b| self.pressed(*b))
    }

    /// Un bouton est-il enfoncé (gâchettes comprises) ?
    pub fn any_button(&self) -> bool {
        self.held != 0
    }

    /// Le joueur s'en sert-il à cette image ? (Un bouton tenu, un stick poussé, une gâchette
    /// enfoncée : le jeu passe à la manette, et les autres commandes se cachent.)
    pub fn used(&self) -> bool {
        let pousse = |s: (f32, f32)| s.0.hypot(s.1) > 0.35;
        self.held != 0
            || self.pressed != 0
            || pousse(self.left)
            || pousse(self.right)
            || self.lt > 0.2
            || self.rt > 0.2
    }
}

/// (Essais) Une manette sans manette : `MINELIB_MANETTE=<xbox|ps|switch>[,<quoi>[@<s>[-<fin>]]…]`.
/// Elle est « branchée » ; chaque `<quoi>` est tenu à partir de `<s>` secondes après le
/// lancement (tout de suite sinon), jusqu'à `<fin>` secondes s'il y en a une : un bouton (a, b, x, y, lb, rb, lt, rt, l3, r3, menu, vue,
/// haut, bas, gauche, droite), `avance` (le stick gauche poussé vers l'avant) ou `regarde` (le
/// stick droit poussé à droite, à moitié). Pour les captures des aides, du menu des actions
/// rares et des réglages ; jamais lu sans cette variable.
struct Essai {
    kind: PadKind,
    /// Ce qui est tenu, de quand à quand (secondes après le lancement).
    tenus: Vec<(String, f32, f32)>,
    depuis: std::time::Instant,
}

impl Essai {
    fn lire(v: &str) -> Option<Essai> {
        let mut mots = v.split(',').map(str::trim);
        let kind = match mots.next()? {
            "ps" | "playstation" => PadKind::PlayStation,
            "switch" => PadKind::Switch,
            "" | "0" => return None,
            _ => PadKind::Xbox,
        };
        let tenus = mots
            .filter(|m| !m.is_empty())
            .map(|m| match m.split_once('@') {
                Some((q, t)) => {
                    let (debut, fin) = match t.split_once('-') {
                        Some((a, b)) => (a.parse().unwrap_or(0.0), b.parse().unwrap_or(f32::MAX)),
                        None => (t.parse().unwrap_or(0.0), f32::MAX),
                    };
                    (q.to_string(), debut, fin)
                }
                None => (m.to_string(), 0.0, f32::MAX),
            })
            .collect();
        Some(Essai {
            kind,
            tenus,
            depuis: std::time::Instant::now(),
        })
    }

    /// L'état de cette manette `t` secondes après le lancement, à la suite de `e`.
    fn image(&self, e: &mut Pad, t: f32) {
        e.end_frame();
        e.kind = self.kind;
        if e.name.is_empty() {
            e.name = "Manette d'essai".to_string();
        }
        let tenu = |q: &str| {
            self.tenus
                .iter()
                .any(|(n, a, b)| n == q && t >= *a && t < *b)
        };
        e.left = if tenu("avance") {
            (0.0, 1.0)
        } else {
            (0.0, 0.0)
        };
        e.right = if tenu("regarde") {
            (0.5, 0.0)
        } else {
            (0.0, 0.0)
        };
        e.set_triggers(
            if tenu("lt") { 1.0 } else { 0.0 },
            if tenu("rt") { 1.0 } else { 0.0 },
        );
        for b in PadButton::ALL {
            if !matches!(b, PadButton::LT | PadButton::RT) {
                e.set(b, tenu(b.jeton()));
            }
        }
    }
}

/// Les manettes branchées, lues à chaque image.
pub struct Pads {
    #[cfg(any(windows, target_os = "macos"))]
    gilrs: Option<gilrs::Gilrs>,
    #[cfg(any(windows, target_os = "macos"))]
    active: Option<gilrs::GamepadId>,
    etat: Pad,
    essai: Option<Essai>,
}

impl Default for Pads {
    fn default() -> Self {
        Self::new()
    }
}

impl Pads {
    pub fn new() -> Self {
        let essai = std::env::var("MINELIB_MANETTE")
            .ok()
            .and_then(|v| Essai::lire(&v));
        #[cfg(any(windows, target_os = "macos"))]
        {
            let gilrs = match gilrs::Gilrs::new() {
                Ok(g) => Some(g),
                Err(e) => {
                    log::warn!("manettes : indisponibles ({e})");
                    None
                }
            };
            Self {
                gilrs,
                active: None,
                etat: Pad::default(),
                essai,
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            Self {
                etat: Pad::default(),
                essai,
            }
        }
    }

    /// La manette est-elle celle des essais (`MINELIB_MANETTE`) ? (Elle joue même quand la
    /// fenêtre du jeu n'est pas devant : les essais tournent sans gestionnaire de fenêtres.)
    pub fn is_test(&self) -> bool {
        self.essai.is_some()
    }

    /// L'état de la manette dont on se sert (la dernière touchée ; au départ, la première
    /// branchée) ; `None` : aucune manette.
    pub fn poll(&mut self) -> Option<Pad> {
        if let Some(essai) = &self.essai {
            essai.image(&mut self.etat, essai.depuis.elapsed().as_secs_f32());
            return Some(self.etat.clone());
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            use gilrs::{Axis, Button, EventType};
            let g = self.gilrs.as_mut()?;
            while let Some(ev) = g.next_event() {
                match ev.event {
                    EventType::Connected => {
                        let p = g.gamepad(ev.id);
                        log::info!(
                            "manette branchée : {} ({:?})",
                            p.name(),
                            PadKind::guess(p.vendor_id(), p.name())
                        );
                    }
                    EventType::Disconnected => {
                        log::info!("manette débranchée : {}", g.gamepad(ev.id).name());
                        if self.active == Some(ev.id) {
                            self.active = None;
                        }
                    }
                    // Un bouton ou un stick franchement poussé : c'est d'elle qu'on se sert.
                    EventType::ButtonPressed(..) => self.active = Some(ev.id),
                    EventType::AxisChanged(_, v, _) if v.abs() > 0.5 => self.active = Some(ev.id),
                    _ => {}
                }
            }
            if self
                .active
                .is_none_or(|id| g.connected_gamepad(id).is_none())
            {
                self.active = g.gamepads().next().map(|(id, _)| id);
                // Une autre manette : rien n'est tenu de l'ancienne.
                self.etat = Pad::default();
            }
            let p = g.connected_gamepad(self.active?)?;
            let e = &mut self.etat;
            e.end_frame();
            e.left = (p.value(Axis::LeftStickX), p.value(Axis::LeftStickY));
            e.right = (p.value(Axis::RightStickX), p.value(Axis::RightStickY));
            let gachette = |b: Button| p.button_data(b).map_or(0.0, |d| d.value());
            e.set_triggers(
                gachette(Button::LeftTrigger2),
                gachette(Button::RightTrigger2),
            );
            for (b, g) in [
                (PadButton::A, Button::South),
                (PadButton::B, Button::East),
                (PadButton::X, Button::West),
                (PadButton::Y, Button::North),
                (PadButton::LB, Button::LeftTrigger),
                (PadButton::RB, Button::RightTrigger),
                (PadButton::L3, Button::LeftThumb),
                (PadButton::R3, Button::RightThumb),
                (PadButton::Menu, Button::Start),
                (PadButton::Vue, Button::Select),
                (PadButton::Haut, Button::DPadUp),
                (PadButton::Bas, Button::DPadDown),
                (PadButton::Gauche, Button::DPadLeft),
                (PadButton::Droite, Button::DPadRight),
            ] {
                e.set(b, p.is_pressed(g));
            }
            if e.name != p.name() {
                e.name = p.name().to_string();
                e.kind = PadKind::guess(p.vendor_id(), p.name());
            }
            Some(e.clone())
        }
        #[cfg(target_os = "android")]
        {
            let (axes, boutons) = winit::platform::android::gamepad()?;
            android(&mut self.etat, axes, boutons);
            Some(self.etat.clone())
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
        {
            None
        }
    }
}

/// (v502) Android : la manette telle qu'Android la donne (`winit::platform::android::gamepad`) :
/// les axes (stick gauche x, y ; droit x, y ; croix x, y ; gâchettes), vers le bas positifs ; les
/// boutons, un bit par code de touche d'Android (96 à 110 : `1 << (code − 96)` ; la croix, 19 à
/// 22 : `1 << (15 + code − 19)`).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn android(e: &mut Pad, axes: [f32; 8], boutons: u32) {
    let b = |code: u32| {
        let bit = match code {
            96..=110 => 1 << (code - 96),
            19..=22 => 1 << (15 + code - 19),
            _ => 0,
        };
        boutons & bit != 0
    };
    e.end_frame();
    // (Vers le haut positif, comme gilrs.)
    e.left = (axes[0], -axes[1]);
    e.right = (axes[2], -axes[3]);
    // Des gâchettes qui ne sont que des boutons (L2, R2 : 104, 105) valent une gâchette à fond.
    let lt = if b(104) { 1.0 } else { axes[6] };
    let rt = if b(105) { 1.0 } else { axes[7] };
    e.set_triggers(lt, rt);
    for (bouton, code) in [
        (PadButton::A, 96),
        (PadButton::B, 97),
        (PadButton::X, 99),
        (PadButton::Y, 100),
        (PadButton::LB, 102),
        (PadButton::RB, 103),
        (PadButton::L3, 106),
        (PadButton::R3, 107),
        (PadButton::Menu, 108),
        (PadButton::Vue, 109),
    ] {
        e.set(bouton, b(code));
    }
    // La croix : ses axes (la plupart des manettes) ou ses touches.
    e.set(PadButton::Haut, axes[5] < -0.5 || b(19));
    e.set(PadButton::Bas, axes[5] > 0.5 || b(20));
    e.set(PadButton::Gauche, axes[4] < -0.5 || b(21));
    e.set(PadButton::Droite, axes[4] > 0.5 || b(22));
    if e.name.is_empty() {
        e.name = "Manette".to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un bouton enfoncé est « pressé » une image, tenu ensuite ; les gâchettes sont des boutons
    /// au-delà de la moitié ; une manette posée sur la table ne sert pas.
    #[test]
    fn les_boutons_se_pressent_une_image_et_se_tiennent() {
        let mut p = Pad::default();
        assert!(!p.used());
        p.set(PadButton::A, true);
        assert!(p.pressed(PadButton::A) && p.held(PadButton::A) && p.used());
        p.end_frame();
        p.set(PadButton::A, true);
        assert!(!p.pressed(PadButton::A) && p.held(PadButton::A));
        p.set(PadButton::A, false);
        assert!(!p.held(PadButton::A) && !p.used());
        p.set_triggers(0.3, 0.9);
        assert!(!p.held(PadButton::LT) && p.held(PadButton::RT) && p.pressed(PadButton::RT));
        assert_eq!((p.lt, p.rt), (0.3, 0.9));
        p.end_frame();
        p.set_triggers(0.0, 0.0);
        assert!(!p.used());
        // Un stick qui ne revient pas tout à fait au milieu (l'usure) ne compte pas.
        p.left = (0.12, -0.2);
        assert!(!p.used());
        p.left = (0.0, 0.8);
        assert!(p.used());
        // Au repos (le jeu n'est pas la fenêtre de devant) : la même manette, rien d'enfoncé.
        p.name = "Essai".into();
        p.set(PadButton::B, true);
        let repos = p.rest();
        assert!(!repos.used() && !repos.any_button() && repos.left == (0.0, 0.0));
        assert_eq!(repos.name, "Essai");
        // Chaque bouton a son bit.
        let mut tous = Pad::default();
        for b in PadButton::ALL {
            assert!(!tous.held(b));
            tous.set(b, true);
        }
        assert_eq!(tous.held.count_ones(), 16);
    }

    /// Chaque bouton a un nom sur chaque famille de manette, et deux boutons d'une même manette
    /// n'ont jamais le même ; le bouton du bas est « A » sur une Xbox, « Croix » sur une
    /// PlayStation, « B » sur une Switch.
    #[test]
    fn chaque_bouton_a_son_nom_sur_chaque_manette() {
        for kind in [PadKind::Xbox, PadKind::PlayStation, PadKind::Switch] {
            let noms: std::collections::HashSet<_> =
                PadButton::ALL.iter().map(|b| b.label(kind)).collect();
            assert_eq!(noms.len(), 16, "{kind:?}");
            assert!(noms.iter().all(|n| !n.is_empty()));
        }
        assert_eq!(PadButton::A.label(PadKind::Xbox), "A");
        assert_eq!(PadButton::A.label(PadKind::PlayStation), "Croix");
        assert_eq!(PadButton::A.label(PadKind::Switch), "B");
        assert_eq!(PadButton::X.label(PadKind::PlayStation), "Carré");
        let jetons: std::collections::HashSet<_> =
            PadButton::ALL.iter().map(|b| b.jeton()).collect();
        assert_eq!(jetons.len(), 16);
    }

    /// (Essais) La manette sans manette : sa famille, ses boutons tenus à partir de leur
    /// seconde (pressés à l'image où ils s'enfoncent), ses sticks.
    #[test]
    fn la_manette_d_essai_tient_ce_qu_on_lui_dit() {
        assert!(Essai::lire("").is_none() && Essai::lire("0").is_none());
        let e = Essai::lire("ps, bas@2, rt, avance").unwrap();
        assert_eq!(e.kind, PadKind::PlayStation);
        let mut p = Pad::default();
        e.image(&mut p, 0.5);
        assert!(p.held(PadButton::RT) && p.pressed(PadButton::RT) && !p.held(PadButton::Bas));
        assert_eq!((p.left, p.right, p.rt), ((0.0, 1.0), (0.0, 0.0), 1.0));
        assert!(p.name.contains("essai") && p.used());
        e.image(&mut p, 2.5);
        assert!(p.pressed(PadButton::Bas) && p.held(PadButton::RT) && !p.pressed(PadButton::RT));
        e.image(&mut p, 3.0);
        assert!(p.held(PadButton::Bas) && !p.pressed(PadButton::Bas));
        // Un bouton tenu de 1 à 2 secondes : relâché ensuite.
        let e = Essai::lire("xbox, a@1-2").unwrap();
        let mut p = Pad::default();
        e.image(&mut p, 1.5);
        assert!(p.held(PadButton::A));
        e.image(&mut p, 2.5);
        assert!(!p.held(PadButton::A));
        // Seule, la famille : branchée, au repos.
        let e = Essai::lire("xbox").unwrap();
        let mut p = Pad::default();
        e.image(&mut p, 1.0);
        assert!(!p.used() && p.kind == PadKind::Xbox);
    }

    /// (v502) Android : les axes (vers le bas positifs) deviennent des sticks vers le haut
    /// positifs ; les boutons par leurs codes d'Android ; la croix par ses axes ou ses touches ;
    /// des gâchettes qui ne sont que des boutons valent une gâchette à fond.
    #[test]
    fn la_manette_d_android() {
        let mut p = Pad::default();
        let bit = |c: u32| {
            if c >= 96 {
                1u32 << (c - 96)
            } else {
                1u32 << (15 + c - 19)
            }
        };
        android(
            &mut p,
            [0.5, -1.0, 0.0, 0.8, 0.0, 1.0, 0.0, 0.7],
            bit(96) | bit(108),
        );
        assert_eq!((p.left, p.right), ((0.5, 1.0), (0.0, -0.8)));
        assert!(p.held(PadButton::A) && p.pressed(PadButton::A) && p.held(PadButton::Menu));
        assert!(p.held(PadButton::Bas) && !p.held(PadButton::Haut));
        assert!(p.held(PadButton::RT) && !p.held(PadButton::LT));
        android(&mut p, [0.0; 8], bit(104) | bit(21));
        assert!(!p.held(PadButton::A) && p.held(PadButton::LT) && p.held(PadButton::Gauche));
        assert_eq!(p.name, "Manette");
    }

    #[test]
    fn la_famille_de_la_manette_vient_du_fabricant_ou_du_nom() {
        assert_eq!(
            PadKind::guess(Some(0x045E), "Xbox Wireless Controller"),
            PadKind::Xbox
        );
        assert_eq!(
            PadKind::guess(Some(0x054C), "Wireless Controller"),
            PadKind::PlayStation
        );
        assert_eq!(
            PadKind::guess(None, "DualSense Wireless Controller"),
            PadKind::PlayStation
        );
        assert_eq!(
            PadKind::guess(Some(0x057E), "Pro Controller"),
            PadKind::Switch
        );
        assert_eq!(PadKind::guess(None, "Manette inconnue"), PadKind::Xbox);
        assert_eq!(
            PadKind::guess(None, "Xbox Wireless Controller"),
            PadKind::Xbox
        );
        assert_eq!(
            PadKind::guess(None, "Wireless Controller"),
            PadKind::PlayStation
        );
    }
}
