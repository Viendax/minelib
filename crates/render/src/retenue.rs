//! (v496) La chaîne d'images de Windows qui retient le jeu.
//!
//! « Sur PC portable, je ne suis pas à autant d'images que l'écran peut, et la consommation du
//! processus ne tire pas autant qu'il peut : corrige ; on devrait avoir la vitesse de l'écran au
//! minimum si les perfs le permettent » (Viendax, 12 décembre ; sa capture : 76 images par
//! seconde, la carte à 65 %, le processeur à 2 %).
//!
//! Son journal du 8 décembre (portable, écran à 144 Hz, mode d'affichage `Mailbox`) : de 9 h 31 à
//! 9 h 41, 72 images par seconde pile (la moitié de l'écran) dans une partie contre des bots,
//! alors que la carte finit chaque image en 3 ms. Le jeu passe 10 ms par image à attendre l'image
//! suivante de la fenêtre (`get_current_texture` : Windows ne rend un jeton de sa chaîne
//! d'images qu'un rafraîchissement sur deux, voir `swap_latency`). Cela commence juste après un
//! retour de la fenêtre au premier plan et cesse au changement de premier plan suivant ; pareil
//! le soir (67 images par seconde devant sa scène, 11 ms d'attente par image). Ni le jeu ni la
//! carte n'y travaillent : c'est la façon dont Windows montre les images de cette fenêtre qui a
//! changé (sur ce portable, la carte NVIDIA dessine et la partie graphique d'Intel affiche).
//!
//! Dans un mode d'affichage qui ne doit jamais retenir le jeu (`Mailbox`, `Immediate`), fenêtre
//! au premier plan, une attente pareille n'a pas lieu d'être : quand elle dure (`HOLD_S`), la
//! chaîne d'images est refaite (comme quand on change le réglage « Image sans déchirure » : Windows
//! choisit de nouveau comment la montrer). Trois essais au plus par épisode (tout de suite, puis
//! `RETRY_S` plus tard), chacun dit au journal avec ce qui était mesuré : si l'attente reste, le
//! journal dira que refaire la chaîne ne suffit pas, et il faudra chercher ailleurs.

/// L'attente moyenne (ms par image) au-delà de laquelle la fenêtre retient le jeu, si elle fait
/// aussi `HOLD_PART` de la durée d'une image.
pub const HOLD_MS: f32 = 2.0;
pub const HOLD_PART: f32 = 0.3;
/// Secondes de suite avant de refaire la chaîne d'images.
pub const HOLD_S: f64 = 1.0;
/// Après l'avoir refaite : secondes de mesures ignorées, puis secondes au moins avant l'essai
/// suivant (le deuxième, le troisième).
const SETTLE_S: f64 = 0.5;
pub const RETRY_S: [f64; 2] = [5.0, 30.0];
/// Essais au plus par épisode ; l'épisode finit après `CALM_S` secondes sans retenue.
pub const TRIES: u8 = 3;
const CALM_S: f64 = 10.0;
/// Temps de lissage des mesures (s).
const TAU: f64 = 0.25;

/// Ce qu'il faut faire : refaire la chaîne d'images (`tries` : le combientième essai de
/// l'épisode), avec ce qui était mesuré (ms par image : l'attente de la fenêtre, l'image
/// entière).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Redo {
    pub tries: u8,
    pub wait_ms: f32,
    pub frame_ms: f32,
}

impl Redo {
    /// La ligne du journal (`hz` : la fréquence de l'écran, si on la connaît).
    pub fn line(&self, hz: Option<f32>) -> String {
        let fps = 1000.0 / self.frame_ms.max(0.01);
        let screen = hz.map_or(String::new(), |h| format!(" pour un écran à {h:.0} Hz"));
        format!(
            "chaîne d'images refaite (essai {} sur {TRIES}) : Windows retenait le jeu {:.1} ms par \
             image dans l'attente de l'image de la fenêtre, sur {:.1} ms ({fps:.0} images par \
             seconde{screen}), dans un mode d'affichage qui ne doit pas le retenir",
            self.tries, self.wait_ms, self.frame_ms,
        )
    }
}

/// Le suivi de l'attente de la fenêtre, image après image.
#[derive(Clone, Debug, Default)]
pub struct Retenue {
    wait: f32,
    frame: f32,
    set: bool,
    last: Option<f64>,
    /// Depuis quand la fenêtre retient le jeu sans interruption.
    held_since: Option<f64>,
    /// La dernière fois qu'elle le retenait.
    held_last: f64,
    tries: u8,
    redone_at: f64,
    /// (Pour le journal.) L'épisode en cours a épuisé ses essais, et on l'a dit.
    pub gave_up: bool,
}

impl Retenue {
    /// Une image vient de finir à l'instant `now` (s) : elle a attendu `wait_ms` l'image de la
    /// fenêtre et duré `frame_ms`. `free` : rien d'autre n'explique une attente (le mode
    /// d'affichage ne plafonne pas, la fenêtre est au premier plan). Rend l'essai à faire.
    pub fn frame(&mut self, now: f64, wait_ms: f32, frame_ms: f32, free: bool) -> Option<Redo> {
        let dt = self.last.map_or(0.0, |l| (now - l).clamp(0.0, 0.25));
        self.last = Some(now);
        if !free {
            // Une attente voulue (synchronisation verticale, fenêtre derrière une autre) : rien
            // à mesurer, et l'épisode s'arrête là.
            *self = Self {
                last: self.last,
                ..Self::default()
            };
            return None;
        }
        // Les images d'avant la chaîne refaite : pas comptées.
        if self.tries > 0 && now - self.redone_at < SETTLE_S {
            return None;
        }
        if !self.set {
            (self.wait, self.frame, self.set) = (wait_ms, frame_ms, true);
        } else {
            let a = (1.0 - (-dt / TAU).exp()) as f32;
            self.wait += (wait_ms - self.wait) * a;
            self.frame += (frame_ms - self.frame) * a;
        }
        let held = self.wait >= HOLD_MS && self.wait >= HOLD_PART * self.frame;
        if !held {
            self.held_since = None;
            if self.tries > 0 && now - self.held_last >= CALM_S {
                // L'épisode est fini : le prochain aura ses essais.
                self.tries = 0;
                self.gave_up = false;
            }
            return None;
        }
        self.held_last = now;
        let since = *self.held_since.get_or_insert(now);
        if now - since < HOLD_S || self.tries >= TRIES {
            return None;
        }
        if self.tries > 0 && now - self.redone_at < RETRY_S[usize::from(self.tries - 1)] {
            return None;
        }
        self.tries += 1;
        self.redone_at = now;
        self.held_since = None;
        let out = Redo {
            tries: self.tries,
            wait_ms: self.wait,
            frame_ms: self.frame,
        };
        self.set = false;
        Some(out)
    }

    /// Les essais de l'épisode sont épuisés et la fenêtre retient toujours le jeu : à dire une
    /// fois au journal (rend vrai cette fois-là).
    pub fn exhausted(&mut self) -> bool {
        let now = self.tries >= TRIES && self.held_since.is_some() && !self.gave_up;
        if now {
            self.gave_up = true;
        }
        now
    }

    /// (Pour le journal.) Ce qui est mesuré en ce moment (ms par image) : l'attente de la
    /// fenêtre, l'image entière.
    pub fn measured(&self) -> (f32, f32) {
        (self.wait, self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seconds` d'images : `wait` ms d'attente de la fenêtre sur `frame` ms par image. Rend les
    /// essais demandés (leur instant et l'essai).
    fn run(
        r: &mut Retenue,
        from: f64,
        seconds: f64,
        wait: f32,
        frame: f32,
        free: bool,
    ) -> Vec<(f64, Redo)> {
        let mut out = Vec::new();
        let mut t = from;
        while t < from + seconds {
            if let Some(a) = r.frame(t, wait, frame, free) {
                out.push((t, a));
            }
            t += f64::from(frame) / 1000.0;
        }
        out
    }

    /// Son portable, le 8 décembre : 72 images par seconde, 10 ms d'attente par image, la carte
    /// à 3 ms. La chaîne d'images est refaite au bout d'une seconde ; si Windows retient encore,
    /// 5 secondes plus tard, puis 30 ; ensuite plus rien pour cet épisode, et on le dit une fois.
    #[test]
    fn the_swap_chain_is_remade_when_windows_holds_the_game() {
        let mut r = Retenue::default();
        // Rien ne le retient : 300 images par seconde, pas d'attente.
        assert!(run(&mut r, 0.0, 5.0, 0.02, 3.3, true).is_empty());
        // Windows rend un jeton un rafraîchissement sur deux.
        let a = run(&mut r, 5.0, 60.0, 10.4, 13.9, true);
        assert_eq!(a.len(), 3, "{a:?}");
        assert!(
            (a[0].0 - 6.0).abs() < 0.8,
            "au bout d'une seconde : {}",
            a[0].0
        );
        assert!(
            (a[1].0 - a[0].0 - 5.0).abs() < 1.0 && (a[2].0 - a[1].0 - 30.0).abs() < 1.0,
            "{a:?}"
        );
        assert_eq!([a[0].1.tries, a[1].1.tries, a[2].1.tries], [1, 2, 3]);
        assert!((a[1].1.wait_ms - 10.4).abs() < 0.2 && (a[1].1.frame_ms - 13.9).abs() < 0.2);
        assert!(r.exhausted() && !r.exhausted(), "dit une fois");
        let l = a[0].1.line(Some(144.0));
        assert!(
            l.starts_with("chaîne d'images refaite (essai 1 sur 3) : Windows retenait le jeu "),
            "{l}"
        );
        assert!(
            l.contains(" images par seconde pour un écran à 144 Hz)"),
            "{l}"
        );
        // La retenue cesse dix secondes : l'épisode suivant a de nouveau ses essais.
        assert!(run(&mut r, 65.0, 11.0, 0.02, 6.9, true).is_empty());
        assert_eq!(run(&mut r, 76.0, 3.0, 10.4, 13.9, true).len(), 1);
    }

    /// Un essai qui suffit : plus rien ensuite. Une attente voulue (synchronisation verticale,
    /// fenêtre pas au premier plan), courte (moins de 2 ms), ou petite devant l'image (la carte
    /// fait la cadence) : jamais rien.
    #[test]
    fn nothing_is_remade_without_a_lasting_hold() {
        let mut r = Retenue::default();
        let a = run(&mut r, 0.0, 3.0, 10.4, 13.9, true);
        assert_eq!(a.len(), 1);
        // La chaîne refaite, Windows ne retient plus.
        assert!(run(&mut r, 3.0, 120.0, 0.02, 6.9, true).is_empty());
        assert!(!r.exhausted());
        let mut r = Retenue::default();
        // Synchronisation verticale demandée, ou fenêtre derrière une autre.
        assert!(run(&mut r, 0.0, 30.0, 5.2, 6.9, false).is_empty());
        // Une seconde de retenue coupée par une perte du premier plan : le compte repart.
        assert!(run(&mut r, 30.0, 0.8, 10.4, 13.9, true).is_empty());
        assert!(run(&mut r, 30.8, 0.2, 10.4, 13.9, false).is_empty());
        assert!(run(&mut r, 31.0, 0.8, 10.4, 13.9, true).is_empty());
        // Attentes courtes, ou petites devant une image lourde.
        let mut r = Retenue::default();
        assert!(run(&mut r, 0.0, 30.0, 1.5, 3.4, true).is_empty());
        assert!(run(&mut r, 30.0, 30.0, 2.5, 25.0, true).is_empty());
        // Un blocage isolé (une image de 200 ms) ne compte pas : il ne dure pas.
        let mut r = Retenue::default();
        assert!(run(&mut r, 0.0, 5.0, 0.02, 3.3, true).is_empty());
        assert!(r.frame(5.0, 190.0, 200.0, true).is_none());
        assert!(run(&mut r, 5.2, 5.0, 0.02, 3.3, true).is_empty());
    }
}
