//! Petits éléments de menu en mode immédiat, dessinés avec les images du pack
//! (`gui/button`, `gui/panel_dark`, `gui/menu_background`…).

use minelib_platform::{Input, Mouse};
use minelib_render::Ui;

pub const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
pub const GREY: [f32; 4] = [0.62, 0.64, 0.70, 1.0];
pub const GOLD: [f32; 4] = [1.0, 0.78, 0.25, 1.0];
pub const RED: [f32; 4] = [1.0, 0.45, 0.40, 1.0];

/// (v414) Couleurs du logo, comme le nom du jeu dans le lanceur : cyan (0x46e1ff) pour la
/// première lettre, magenta (0xeb46ff) pour la dernière, en sRGB.
const LOGO_CYAN: [f32; 3] = [70.0, 225.0, 255.0];
const LOGO_MAGENTA: [f32; 3] = [235.0, 70.0, 255.0];

/// Couleur de la lettre `i` sur `n` du nom du jeu. Mélangée en sRGB comme dans le lanceur,
/// puis passée en lumière linéaire : l'interface est dessinée sur un écran sRGB, qui
/// encode lui-même ce qu'il reçoit (sans cela, les couleurs seraient délavées).
pub fn logo_color(i: usize, n: usize) -> [f32; 4] {
    let s = logo_color_srgb(i, n);
    let c = |k: usize| {
        let v = s[k] as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [c(0), c(1), c(2), 1.0]
}

/// (v526) La même couleur, en sRGB (0 à 255) : la barre de l'écran de lancement de l'iPhone
/// (`GameLoop::splash_colors`), dessinée par iOS avant le jeu.
pub fn logo_color_srgb(i: usize, n: usize) -> [u8; 3] {
    let t = i as f32 / (n.max(2) - 1) as f32;
    let c = |k: usize| (LOGO_CYAN[k] + (LOGO_MAGENTA[k] - LOGO_CYAN[k]) * t).round() as u8;
    [c(0), c(1), c(2)]
}

thread_local! {
    /// (v495) Le clic gauche en cours a déjà servi à son appui (pris par une barre de
    /// défilement, une touche à régler…) : son relâcher n'actionne aucun bouton. Remis à faux à
    /// chaque nouvel appui.
    static PRESS_USED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// (v510) Sur téléphone (`toile.rs`) : l'échelle des menus, donnée par la taille réelle de
    /// l'écran (sinon : la plus grande qui leur laisse 300 points de haut).
    static ECHELLE: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    /// (v510) Le doigt qui fait défiler la liste qui est sous lui : pixels de cette image (vers
    /// le bas positif : le contenu suit le doigt), et ce qui reste de moins d'une ligne.
    static GLISSE: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    static GLISSE_RESTE: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    /// (v510) La liste sous le curseur à cette image : peut-elle défiler vers le haut, vers le
    /// bas (pour décider, à l'image suivante, qui défile : elle ou la toile).
    static SOUS: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) };
    /// (v510) Le défilement de la toile (pixels) : les champs de texte disent où ils sont à
    /// l'écran (le clavier à l'écran ne doit pas les cacher).
    static DEFILE: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    /// (v510) Le bas de ce qu'un menu rangé pour le téléphone a dessiné (en points de menu) :
    /// la toile fait cette hauteur à l'image suivante.
    static CONTENU: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
    /// (v510) La hauteur de l'écran (pixels) sous la toile : ce qui s'en voit.
    static VUE_H: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// (v510) Les menus sont-ils sur la toile d'un téléphone (`toile.rs`) ? Ils s'y rangent pour le
/// téléphone : une colonne, moins de choses côte à côte, ce qui ne tient pas plus bas (la toile
/// défile au doigt).
pub fn telephone() -> bool {
    ECHELLE.with(|e| e.get()).is_some()
}

/// (v517) L'échelle de l'interface en jeu (barre d'objets, cœurs, inventaire, tchat, écran du
/// FPS, menu d'achat, tableau des scores…) pour un écran de `h` pixels de haut : sur PC et sur
/// tablette, la plus grande qui leur laisse 360 points de haut, comme avant ; sur un téléphone
/// (moins de 520 dp de haut : un téléphone couché), 270 : « l'interface en jeu est encore petite
/// sur téléphone » (une case de la barre d'objets faisait 3,5 mm sur un iPhone 13, 4,7 mm
/// maintenant ; un tiers de plus partout).
pub fn echelle_jeu(h: f32) -> f32 {
    (h / hauteur_jeu(h, crate::toile::active(), crate::toile::densite()))
        .floor()
        .max(1.0)
}

/// (v517) Les points de haut que garde l'interface en jeu (voir `echelle_jeu`).
pub fn hauteur_jeu(h: f32, telephone: bool, densite: f32) -> f32 {
    if telephone && h / densite.max(1.0) < 520.0 {
        270.0
    } else {
        360.0
    }
}

/// (v510) Le bas de ce qu'a dessiné le menu de cette image (points de menu), s'il l'a dit
/// (`Ctx::contenu`), et on l'oublie.
pub fn prends_contenu() -> Option<f32> {
    CONTENU.with(|c| c.take())
}

/// (v510) L'échelle des menus pour un écran de `h` pixels de haut (pixels par point de menu) :
/// celle de la toile du téléphone si elle sert (`impose_echelle`), sinon la plus grande qui
/// laisse 300 points de haut (au plus 6).
pub fn echelle(h: f32) -> f32 {
    ECHELLE
        .with(|e| e.get())
        .unwrap_or_else(|| (h / 300.0).floor().clamp(1.0, 6.0))
}

/// (v510) La toile du téléphone donne l'échelle des menus de cette image (`None` : plus de
/// toile), et son défilement (pixels).
pub fn impose_echelle(e: Option<f32>, defile: f32) {
    ECHELLE.with(|c| c.set(e));
    DEFILE.with(|c| c.set(defile));
}

/// (v510) Ce qui se voit de la toile du téléphone : sa hauteur à l'écran (pixels), donnée avec
/// l'échelle (`impose_echelle`).
pub fn impose_vue(h: f32) {
    VUE_H.with(|c| c.set(h));
}

/// (v510) Le glissé du doigt pour la liste qui est sous lui, à cette image (pixels) ; `fin` : le
/// doigt s'est levé (ce qui restait de moins d'une ligne est oublié).
pub fn glisse_liste(dy: f32, fin: bool) {
    GLISSE.with(|g| g.set(dy));
    if fin {
        GLISSE_RESTE.with(|g| g.set(0.0));
    }
}

/// (v510) La liste qui était sous le curseur à l'image qui vient d'être dessinée (peut-elle
/// défiler vers le haut, vers le bas), et on l'oublie.
pub fn liste_sous() -> Option<(bool, bool)> {
    SOUS.with(|s| s.take())
}

pub struct Ctx<'a> {
    pub ui: &'a mut Ui,
    pub cursor: Option<(f32, f32)>,
    /// Le clic gauche vient d'être appuyé (cette image) : ce qui se prend à l'appui (un champ
    /// de texte, un curseur ou une barre qu'on tire, un clic ailleurs qui referme une liste).
    pub click: bool,
    /// (v495) Le clic gauche vient d'être relâché (cette image), et où il avait été appuyé :
    /// les boutons n'agissent qu'à ce moment (`clicked`, règle des boutons du jeu).
    pub release: bool,
    pub press_at: Option<(f32, f32)>,
    pub held: bool,
    pub w: f32,
    pub h: f32,
    /// Échelle de l'interface (pixels écran par pixel de texture).
    pub s: f32,
}

impl<'a> Ctx<'a> {
    pub fn new(ui: &'a mut Ui, input: &Input, size: (u32, u32)) -> Self {
        let (w, h) = (size.0 as f32, size.1 as f32);
        if input.mouse_pressed(Mouse::Left) {
            PRESS_USED.with(|u| u.set(false));
        }
        Self {
            ui,
            cursor: input.cursor,
            click: input.mouse_pressed(Mouse::Left),
            release: input.mouse_released(Mouse::Left),
            press_at: input.mouse_pressed_at(Mouse::Left),
            held: input.mouse_held(Mouse::Left),
            w,
            h,
            s: echelle(h),
        }
    }

    /// (v510) Sur la toile d'un téléphone : le bas de ce que ce menu a dessiné (pixels de la
    /// toile) ; elle fait cette hauteur (et un peu d'air) à l'image suivante.
    pub fn contenu(&self, y: f32) {
        let unites = y / self.s + 8.0;
        CONTENU.with(|c| c.set(Some(c.get().map_or(unites, |v: f32| v.max(unites)))));
    }

    /// (v510) La part de ce menu qui se voit à l'écran : son haut et sa hauteur (pixels du
    /// menu). Sur la toile d'un téléphone, ce qui n'est pas défilé ; sinon, tout le menu. Une
    /// question posée par-dessus le menu (une confirmation) s'y met.
    pub fn vue(&self) -> (f32, f32) {
        if telephone() {
            let h = VUE_H.with(|v| v.get());
            (
                DEFILE.with(|d| d.get()),
                if h > 0.0 { h.min(self.h) } else { self.h },
            )
        } else {
            (0.0, self.h)
        }
    }

    /// (v510) L'échelle des petits textes (les explications sous un réglage) : la moitié de
    /// celle des menus sur PC ; sur un téléphone, les deux tiers (lisibles sous le doigt).
    pub fn ds(&self) -> f32 {
        if telephone() {
            (self.s * 2.0 / 3.0).floor().max(1.0)
        } else {
            (self.s / 2.0).floor().max(1.0)
        }
    }

    pub fn hovered(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.cursor
            .is_some_and(|(cx, cy)| cx >= x && cx < x + w && cy >= y && cy < y + h)
    }

    /// (v495) RÈGLE DES BOUTONS DU JEU (`claude/regles-des-boutons.md`) : le bouton du
    /// rectangle donné agit au relâcher du clic gauche, et seulement si ce clic a été appuyé sur
    /// lui et relâché sur lui (et n'a pas déjà servi à son appui, `use_press`). Tant que le clic
    /// est tenu, rien ; relâché ailleurs, rien.
    pub fn clicked(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let inside = |p: Option<(f32, f32)>| {
            p.is_some_and(|(px, py)| px >= x && px < x + w && py >= y && py < y + h)
        };
        self.release
            && !PRESS_USED.with(|u| u.get())
            && inside(self.cursor)
            && inside(self.press_at)
    }

    /// (v495) Le clic gauche qui vient d'être appuyé sert ici (une barre qu'on tire, une touche
    /// à régler) : plus rien d'autre ne le prend, ni à l'appui ni à son relâcher.
    pub fn use_press(&mut self) {
        self.click = false;
        PRESS_USED.with(|u| u.set(true));
    }

    /// Fond de menu du pack, en mosaïque. (v490) Sur tout l'écran, bords compris (sous
    /// l'encoche et le trait d'accueil d'un téléphone : seul le fond y va).
    pub fn background(&mut self) {
        let s = self.s * 2.0;
        let [l, t, r, b] = self.ui.safe();
        self.ui.tiled(
            "gui/menu_background",
            -l,
            -t,
            self.w + l + r,
            self.h + t + b,
            s,
            WHITE,
        );
    }

    /// Voile sombre (menu par-dessus le jeu). (v490) Sur tout l'écran, bords compris.
    pub fn dim(&mut self, alpha: f32) {
        let [l, t, r, b] = self.ui.safe();
        self.ui.rect(
            -l,
            -t,
            self.w + l + r,
            self.h + t + b,
            [0.0, 0.0, 0.0, alpha],
        );
    }

    pub fn text_center(&mut self, text: &str, y: f32, scale: f32, color: [f32; 4]) {
        // (v495) Jamais de texte qui sort de l'écran (« le texte sort de la zone affichée,
        // corrige », Viendax) : plus petit, puis coupé, comme les boutons. Un texte qui doit
        // rester lisible en entier passe par `text_center_wrapped`.
        let max_w = self.w - 4.0 * self.s;
        let mut ts = scale;
        while ts > 1.0 && Ui::text_width(text, ts) > max_w {
            ts = (ts - 1.0).max(1.0);
        }
        let text = fit(text, max_w, ts);
        let tw = Ui::text_width(&text, ts);
        self.ui.text((self.w - tw) / 2.0, y, ts, color, text);
    }

    /// (v495) Texte centré coupé en lignes (par mots) à la largeur de l'écran, l'une sous
    /// l'autre tous les `line_h` pixels : il ne sort jamais de l'écran et se lit en entier.
    /// Coupé dans la langue affichée. Renvoie le nombre de lignes.
    pub fn text_center_wrapped(
        &mut self,
        text: &str,
        y: f32,
        scale: f32,
        line_h: f32,
        color: [f32; 4],
    ) -> usize {
        let lines = crate::friends::wrap(&minelib_render::tr(text), self.w - 8.0 * self.s, scale);
        for (i, line) in lines.iter().enumerate() {
            let tw = Ui::text_width(line, scale);
            self.ui.text(
                (self.w - tw) / 2.0,
                y + i as f32 * line_h,
                scale,
                color,
                line,
            );
        }
        lines.len()
    }

    /// (v414) Le nom du jeu aux couleurs du logo (`logo_color`), lettre par lettre, centré
    /// sur `cx`.
    pub fn logo_title(&mut self, text: &str, cx: f32, y: f32, scale: f32) {
        let n = text.chars().count();
        let x = cx - n as f32 * 8.0 * scale / 2.0;
        for (i, ch) in text.chars().enumerate() {
            let at = x + i as f32 * 8.0 * scale;
            self.ui.text(at, y, scale, logo_color(i, n), ch.to_string());
        }
    }

    /// Largeur de la barre de défilement des listes.
    pub fn bar_w(&self) -> f32 {
        6.0 * self.s
    }

    /// Barre de défilement verticale (comme celle des touches et de l'inventaire créatif),
    /// en `x`, de `y` à `y + h`, pour `rows` lignes dont `visible` à l'écran. On attrape le
    /// curseur et la liste suit la souris ; un clic dans la barre y saute. Rien n'est
    /// dessiné si tout tient. `drag` : la barre est tenue (à garder d'une image à l'autre).
    #[allow(clippy::too_many_arguments)]
    pub fn scrollbar(
        &mut self,
        x: f32,
        y: f32,
        h: f32,
        rows: usize,
        visible: usize,
        scroll: &mut usize,
        drag: &mut bool,
    ) {
        let s = self.s;
        let max = rows.saturating_sub(visible);
        if max == 0 {
            *scroll = 0;
            *drag = false;
            return;
        }
        let bw = self.bar_w();
        if let Some((mx, my)) = self.cursor {
            if self.click && mx >= x - 3.0 * s && mx <= x + bw + 3.0 * s && my >= y && my <= y + h {
                *drag = true;
                self.use_press();
            }
            if *drag {
                let frac = ((my - y) / h).clamp(0.0, 1.0);
                let first = frac * rows as f32 - visible as f32 / 2.0;
                *scroll = first.round().max(0.0) as usize;
            }
        }
        if !self.held {
            *drag = false;
        }
        *scroll = (*scroll).min(max);
        let shown = (visible as f32 / rows as f32).min(1.0);
        let start = *scroll as f32 / rows as f32;
        self.ui.rect(x, y, bw, h, [0.041, 0.041, 0.05, 1.0]);
        self.ui.rect(
            x + s,
            y + h * start,
            bw - 2.0 * s,
            (h * shown).max(4.0 * s),
            [0.578, 0.578, 0.64, 1.0],
        );
    }

    /// Molette au-dessus d'une liste : une ligne à la fois. (v510) Et le doigt qui glisse dessus
    /// (téléphone) : elle le suit, ligne par ligne (`ligne` : la hauteur d'une ligne, en pixels).
    pub fn wheel(
        input: &Input,
        over: bool,
        rows: usize,
        visible: usize,
        ligne: f32,
        scroll: &mut usize,
    ) {
        let max = rows.saturating_sub(visible);
        if over && rows > visible {
            let reste = GLISSE_RESTE.with(|r| r.get()) + GLISSE.with(|g| g.replace(0.0));
            let n = (reste / ligne.max(1.0)).trunc();
            GLISSE_RESTE.with(|r| r.set(reste - n * ligne.max(1.0)));
            if n > 0.0 {
                *scroll = scroll.saturating_sub(n as usize);
            } else if n < 0.0 {
                *scroll += (-n) as usize;
            }
        }
        if over && input.scroll.abs() >= 1.0 && rows > visible {
            *scroll = if input.scroll > 0.0 {
                scroll.saturating_sub(1)
            } else {
                *scroll + 1
            };
        }
        *scroll = (*scroll).min(max);
        if over && rows > visible {
            SOUS.with(|s| s.set(Some((*scroll > 0, *scroll < max))));
        }
    }

    /// (v510) Une liste qui défile à sa façon (pas avec `wheel`) dit qu'elle est sous le
    /// curseur (peut-elle défiler vers le haut, vers le bas), et prend le glissé du doigt :
    /// rendu en lignes (positif : le contenu descend, on remonte dans la liste).
    pub fn liste_ici(ligne: f32, haut: bool, bas: bool) -> i32 {
        SOUS.with(|s| s.set(Some((haut, bas))));
        let reste = GLISSE_RESTE.with(|r| r.get()) + GLISSE.with(|g| g.replace(0.0));
        let n = (reste / ligne.max(1.0)).trunc();
        GLISSE_RESTE.with(|r| r.set(reste - n * ligne.max(1.0)));
        n as i32
    }

    /// Bouton centré horizontalement en `cx`. Largeur en pixels de texture (×`s`).
    /// Renvoie vrai s'il vient d'être cliqué.
    pub fn button(&mut self, label: &str, cx: f32, y: f32, width: f32, enabled: bool) -> bool {
        let s = self.s;
        let (w, h) = (width * s, 20.0 * s);
        let x = cx - w / 2.0;
        let hover = enabled && self.hovered(x, y, w, h);
        let sprite = if !enabled {
            "gui/button_disabled"
        } else if hover {
            "gui/button_hover"
        } else {
            "gui/button"
        };
        self.ui.nine_slice(sprite, x, y, w, h, 3.0, s);
        // Jamais de texte qui dépasse : plus petit, puis coupé.
        let mut ts = s;
        while ts > 1.0 && Ui::text_width(label, ts) > w - 6.0 * s {
            ts -= 1.0;
        }
        let label = &fit(label, w - 4.0 * s, ts);
        let tw = Ui::text_width(label, ts);
        let color = if enabled { WHITE } else { GREY };
        self.ui.text(
            x + (w - tw) / 2.0,
            y + (h - 8.0 * ts) / 2.0,
            ts,
            color,
            label,
        );
        // (v495) Au relâcher, sur lui, d'un clic appuyé sur lui (avant : dès l'appui).
        hover && self.clicked(x, y, w, h)
    }

    /// (v495) « Une option qui nécessite un redémarrage du jeu, comme changer de carte
    /// graphique : scinde le bouton en deux parties, à droite un bouton pour redémarrer, juste
    /// l'icône » (Viendax, 12 décembre). Le bouton de l'option (centré en `cx`, `width` en
    /// tout), coupé en deux : l'option à gauche, et à droite un bouton carré avec la flèche
    /// qui tourne (↻), actif seulement quand le changement attend un redémarrage
    /// (`pending`). Rend (option cliquée, redémarrer cliqué), au relâcher comme tout bouton.
    pub fn button_with_restart(
        &mut self,
        label: &str,
        cx: f32,
        y: f32,
        width: f32,
        enabled: bool,
        pending: bool,
    ) -> (bool, bool) {
        let s = self.s;
        let (w, h) = (width * s, 20.0 * s);
        let x = cx - w / 2.0;
        // L'option : toute la largeur, moins le carré de droite et un petit écart.
        let left_w = width - 22.0;
        let option = self.button(label, x + left_w * s / 2.0, y, left_w, enabled);
        let restart = self.restart_button(x + w - h, y, h, enabled && pending);
        (option, restart)
    }

    /// (v495) Le bouton carré « redémarrer le jeu » (côté `size` pixels, coin en `x`, `y`) :
    /// juste l'icône, une flèche qui tourne (↻). Gris quand il n'y a rien à redémarrer.
    pub fn restart_button(&mut self, x: f32, y: f32, size: f32, enabled: bool) -> bool {
        let s = self.s;
        let hover = enabled && self.hovered(x, y, size, size);
        let sprite = if !enabled {
            "gui/button_disabled"
        } else if hover {
            "gui/button_hover"
        } else {
            "gui/button"
        };
        self.ui.nine_slice(sprite, x, y, size, size, 3.0, s);
        let color = if enabled { WHITE } else { GREY };
        let (cx, cy) = (x + size / 2.0, y + size / 2.0);
        let r = size * 0.28;
        let t = (size * 0.09).max(1.0);
        // L'arc : de 40° à 320° (ouvert en haut à droite), en petits traits.
        let steps = 14;
        let (a0, a1) = (40f32.to_radians(), 320f32.to_radians());
        let at = |a: f32| (cx + r * a.cos(), cy - r * a.sin());
        for k in 0..steps {
            let (p, q) = (
                a0 + (a1 - a0) * k as f32 / steps as f32,
                a0 + (a1 - a0) * (k + 1) as f32 / steps as f32,
            );
            let (p, q) = (at(p), at(q));
            self.ui.line(p.0, p.1, q.0, q.1, t, color);
        }
        // La pointe de la flèche, au bout de l'arc (à 40°), dans le sens des aiguilles d'une
        // montre (l'arc parcouru de 320° à 40° en passant par le bas, la gauche et le haut).
        let tip = at(a0);
        let dir = (a0.sin(), a0.cos());
        let (back, side) = ((-dir.0, -dir.1), (dir.1, -dir.0));
        let k = r * 0.6;
        for sign in [1.0f32, -1.0] {
            let e = (
                tip.0 + k * (back.0 * 0.8 + side.0 * 0.6 * sign),
                tip.1 + k * (back.1 * 0.8 + side.1 * 0.6 * sign),
            );
            self.ui.line(tip.0, tip.1, e.0, e.1, t, color);
        }
        hover && self.clicked(x, y, size, size)
    }

    /// Curseur horizontal centré en `cx`. `frac` = position actuelle (0..1).
    /// `drag` mémorise le curseur tenu d'une image à l'autre (identifiant `id`).
    /// Renvoie la nouvelle position quand l'utilisateur le déplace.
    #[allow(clippy::too_many_arguments)]
    pub fn slider(
        &mut self,
        id: u32,
        drag: &mut Option<u32>,
        label: &str,
        frac: f32,
        cx: f32,
        y: f32,
        width: f32,
    ) -> Option<f32> {
        let s = self.s;
        let (w, h) = (width * s, 20.0 * s);
        let x = cx - w / 2.0;
        let hover = self.hovered(x, y, w, h);
        if hover && self.click {
            *drag = Some(id);
        }
        if !self.held && *drag == Some(id) {
            *drag = None;
        }
        let active = *drag == Some(id);
        self.ui
            .nine_slice("gui/button_disabled", x, y, w, h, 3.0, s);
        let knob = 8.0 * s;
        let mut f = frac.clamp(0.0, 1.0);
        let mut changed = None;
        if active {
            if let Some((mx, _)) = self.cursor {
                let nf = ((mx - x - knob / 2.0) / (w - knob)).clamp(0.0, 1.0);
                if (nf - f).abs() > 1e-6 {
                    f = nf;
                    changed = Some(nf);
                }
            }
        }
        let kx = x + f * (w - knob);
        let sprite = if hover || active {
            "gui/button_hover"
        } else {
            "gui/button"
        };
        self.ui.nine_slice(sprite, kx, y, knob, h, 3.0, s);
        // (v271) Comme les boutons : jamais de texte qui dépasse (plus petit, puis coupé),
        // pour les curseurs rétrécis des paramètres graphiques sur deux colonnes.
        let mut ts = s;
        while ts > 1.0 && Ui::text_width(label, ts) > w - 6.0 * s {
            ts -= 1.0;
        }
        let label = &fit(label, w - 4.0 * s, ts);
        let tw = Ui::text_width(label, ts);
        self.ui
            .text(x + (w - tw) / 2.0, y + (h - 8.0 * ts) / 2.0, ts, WHITE, label);
        changed
    }

    /// Cadre sombre (listes, champs).
    pub fn frame(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.ui
            .nine_slice("gui/panel_dark", x, y, w, h, 4.0, self.s);
    }

    /// Champ de texte. Renvoie vrai s'il vient d'être cliqué (prise du focus).
    #[allow(clippy::too_many_arguments)]
    pub fn text_field(
        &mut self,
        label: &str,
        value: &str,
        placeholder: &str,
        cx: f32,
        y: f32,
        width: f32,
        focused: bool,
        time: f32,
    ) -> bool {
        let s = self.s;
        let (w, h) = (width * s, 20.0 * s);
        let x = cx - w / 2.0;
        self.ui.text(x, y - 11.0 * s, s, GREY, label);
        self.frame(x, y, w, h);
        let tapped = self.hovered(x, y, w, h) && self.click;
        if focused {
            self.ui.rect(x, y + h - s, w, s, GOLD);
        }
        // (v477) Sur téléphone : le champ qui a la main ouvre le clavier à l'écran. (v484) Une
        // tape hors des champs, ou « Retour », le referme, même si ce champ garde la main ; une
        // tape sur un champ le rouvre.
        minelib_platform::text_field(focused, tapped);
        // (v490) Et le jeu remonte l'interface pour qu'il reste visible au-dessus du clavier
        // (où il est sans ce décalage : le bord du haut de l'écran, sans celui du clavier).
        if focused {
            // (v510) Sur la toile d'un téléphone : là où il est à l'écran, défilement compris.
            minelib_platform::focused_field(
                y + h + minelib_platform::safe_insets()[1] - DEFILE.with(|d| d.get()),
            );
        }
        let ty = y + (h - 8.0 * s) / 2.0;
        if value.is_empty() && !focused {
            self.ui.text(x + 5.0 * s, ty, s, GREY, placeholder);
        } else {
            self.ui.text(x + 5.0 * s, ty, s, WHITE, value);
            if focused && (time * 2.0).fract() < 0.5 {
                let cx = x + 5.0 * s + Ui::text_width(value, s);
                self.ui.rect(cx + s, ty, s, 8.0 * s, WHITE);
            }
        }
        tapped
    }

    /// Ligne cliquable d'une liste. Renvoie vrai si cliquée.
    #[allow(clippy::too_many_arguments)]
    pub fn list_row(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        title: &str,
        detail: &str,
        selected: bool,
    ) -> bool {
        let s = self.s;
        let hover = self.hovered(x, y, w, h);
        if selected {
            self.ui.rect(x, y, w, h, [0.85, 0.85, 0.9, 0.9]);
            self.ui.rect(
                x + s,
                y + s,
                w - 2.0 * s,
                h - 2.0 * s,
                [0.05, 0.05, 0.07, 0.95],
            );
        } else if hover {
            self.ui.rect(x, y, w, h, [1.0, 1.0, 1.0, 0.08]);
        }
        let room = w - 8.0 * s;
        self.ui
            .text(x + 6.0 * s, y + 4.0 * s, s, WHITE, fit(title, room, s));
        let ds = (s / 2.0).floor().max(1.0);
        self.ui
            .text(x + 6.0 * s, y + 15.0 * s, ds, GREY, fit(detail, room, ds));
        // (v495) Comme les boutons : au relâcher, sur la même ligne que l'appui.
        hover && self.clicked(x, y, w, h)
    }
}

/// (v490) Le texte coupé en lignes d'au plus `max_w` pixels à l'échelle `scale`, aux espaces
/// (un mot plus long qu'une ligne est coupé où il faut). « Un message trop grand en haut de
/// l'écran, mets-le à la ligne, PC et mobile » (Viendax, 12 décembre) : avant, il sortait de
/// l'écran des deux côtés.
pub fn wrap(text: &str, max_w: f32, scale: f32) -> Vec<String> {
    let max = ((max_w / (8.0 * scale)).floor() as usize).max(1);
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut n = 0;
        for word in para.split_whitespace() {
            let mut w: Vec<char> = word.chars().collect();
            // Un mot plus long qu'une ligne : coupé.
            while w.len() > max {
                if n > 0 {
                    lines.push(std::mem::take(&mut line));
                    n = 0;
                }
                lines.push(w.drain(..max).collect());
            }
            let need = w.len() + usize::from(n > 0);
            if n + need > max && n > 0 {
                lines.push(std::mem::take(&mut line));
                n = 0;
            }
            if n > 0 {
                line.push(' ');
                n += 1;
            }
            n += w.len();
            line.extend(w);
        }
        lines.push(line);
    }
    lines
}

/// Coupe un texte pour qu'il tienne dans `max_w` pixels (avec « … »).
pub fn fit(text: &str, max_w: f32, scale: f32) -> String {
    // Coupé dans la langue affichée.
    let text = &minelib_render::tr(text);
    if Ui::text_width(text, scale) <= max_w {
        return text.to_string();
    }
    let mut out: String = text.to_string();
    while !out.is_empty() && Ui::text_width(&format!("{out}…"), scale) > max_w {
        out.pop();
    }
    format!("{out}…")
}

/// Applique la saisie clavier à un champ de texte (caractères tapés + effacement).
pub fn edit_text(value: &mut String, input: &Input, max_len: usize) {
    for c in input.text.chars() {
        if value.chars().count() < max_len {
            value.push(c);
        }
    }
    if input.pressed(minelib_platform::KeyCode::Backspace) {
        value.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v517) L'interface en jeu garde 270 points de haut sur un téléphone couché (plus
    /// grande), 360 sur PC et sur tablette (comme avant).
    #[test]
    fn the_game_interface_is_bigger_on_a_phone_only() {
        // iPhone 13 couché : 1 170 pixels à 3 par point (390 points) → échelle 4 au lieu de 3.
        assert_eq!(hauteur_jeu(1170.0, true, 3.0), 270.0);
        assert_eq!((1170.0 / hauteur_jeu(1170.0, true, 3.0)).floor(), 4.0);
        // Un téléphone Android de 1 080 pixels à 2,625 → 4 au lieu de 3.
        assert_eq!((1080.0 / hauteur_jeu(1080.0, true, 2.625)).floor(), 4.0);
        // Un iPad (1 536 pixels à 2 : 768 points) : comme avant.
        assert_eq!(hauteur_jeu(1536.0, true, 2.0), 360.0);
        // Un PC : comme avant.
        assert_eq!(hauteur_jeu(1080.0, false, 1.0), 360.0);
        assert_eq!(hauteur_jeu(720.0, false, 1.25), 360.0);
    }

    /// (v490) « Un message trop grand en haut de l'écran, mets-le à la ligne » : aucune ligne ne
    /// dépasse la largeur donnée, aucun mot n'est perdu, et un message court reste sur une ligne.
    #[test]
    fn un_message_trop_long_passe_a_la_ligne() {
        let texte = "Serveurs de construction : le relais ne répond pas, nouvel essai dans \
                     quelques secondes (vérifie ta connexion à Internet)";
        // Un téléphone tenu en paysage, à l'échelle 3 : 26 lettres par ligne.
        let lignes = wrap(texte, 26.0 * 8.0 * 3.0, 3.0);
        assert!(lignes.len() > 1, "{lignes:?}");
        for l in &lignes {
            assert!(
                Ui::text_width(l, 3.0) <= 26.0 * 8.0 * 3.0,
                "trop longue : {l:?}"
            );
            assert!(!l.starts_with(' ') && !l.ends_with(' '), "{l:?}");
        }
        let mots = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(mots(&lignes.join(" ")), mots(texte), "aucun mot perdu");
        // Court : une seule ligne, inchangée.
        assert_eq!(
            wrap("Compte créé", 600.0, 2.0),
            vec!["Compte créé".to_string()]
        );
        // Un mot plus long que la ligne (une adresse) : coupé, rien de perdu.
        let long = wrap("abcdefghijklmnopqrstuvwxyz", 10.0 * 8.0, 1.0);
        assert_eq!(long, vec!["abcdefghij", "klmnopqrst", "uvwxyz"]);
        // Les retours à la ligne du message sont gardés.
        assert_eq!(wrap("un\ndeux", 800.0, 1.0), vec!["un", "deux"]);
    }

    #[test]
    fn the_title_has_the_colours_of_the_logo() {
        // Comme dans le lanceur : cyan à la première lettre, magenta à la dernière, en sRGB.
        let srgb = |c: [f32; 4]| -> [u8; 3] {
            let e = |v: f32| {
                let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
                (v * 255.0).round() as u8
            };
            [e(c[0]), e(c[1]), e(c[2])]
        };
        assert_eq!(srgb(logo_color(0, 7)), [70, 225, 255]);
        assert_eq!(srgb(logo_color(6, 7)), [235, 70, 255]);
        assert_eq!(srgb(logo_color(3, 7)), [153, 148, 255]);
        assert_eq!(logo_color(0, 7)[3], 1.0);
    }
}
