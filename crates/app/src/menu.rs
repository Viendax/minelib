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
    let t = i as f32 / (n.max(2) - 1) as f32;
    let c = |k: usize| {
        let v = (LOGO_CYAN[k] + (LOGO_MAGENTA[k] - LOGO_CYAN[k]) * t).round() / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [c(0), c(1), c(2), 1.0]
}

pub struct Ctx<'a> {
    pub ui: &'a mut Ui,
    pub cursor: Option<(f32, f32)>,
    pub click: bool,
    pub held: bool,
    pub w: f32,
    pub h: f32,
    /// Échelle de l'interface (pixels écran par pixel de texture).
    pub s: f32,
}

impl<'a> Ctx<'a> {
    pub fn new(ui: &'a mut Ui, input: &Input, size: (u32, u32)) -> Self {
        let (w, h) = (size.0 as f32, size.1 as f32);
        Self {
            ui,
            cursor: input.cursor,
            click: input.mouse_pressed(Mouse::Left),
            held: input.mouse_held(Mouse::Left),
            w,
            h,
            s: (h / 300.0).floor().clamp(1.0, 6.0),
        }
    }

    pub fn hovered(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        self.cursor
            .is_some_and(|(cx, cy)| cx >= x && cx < x + w && cy >= y && cy < y + h)
    }

    /// Fond de menu du pack, en mosaïque.
    pub fn background(&mut self) {
        let s = self.s * 2.0;
        self.ui
            .tiled("gui/menu_background", 0.0, 0.0, self.w, self.h, s, WHITE);
    }

    /// Voile sombre (menu par-dessus le jeu).
    pub fn dim(&mut self, alpha: f32) {
        self.ui
            .rect(0.0, 0.0, self.w, self.h, [0.0, 0.0, 0.0, alpha]);
    }

    pub fn text_center(&mut self, text: &str, y: f32, scale: f32, color: [f32; 4]) {
        let tw = Ui::text_width(text, scale);
        self.ui.text((self.w - tw) / 2.0, y, scale, color, text);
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
                self.click = false;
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

    /// Molette au-dessus d'une liste : une ligne à la fois.
    pub fn wheel(input: &Input, over: bool, rows: usize, visible: usize, scroll: &mut usize) {
        if over && input.scroll.abs() >= 1.0 && rows > visible {
            *scroll = if input.scroll > 0.0 {
                scroll.saturating_sub(1)
            } else {
                *scroll + 1
            };
        }
        *scroll = (*scroll).min(rows.saturating_sub(visible));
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
        hover && self.click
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
        hover && self.click
    }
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
