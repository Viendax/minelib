//! Fiabilité des relais : ce qu'on mesure d'un chemin, la marge d'erreur de cette mesure,
//! et la règle qui en tire un ordre. La méthode complète est dans `claude/fiabilite-relais.md`.
//!
//! Trois principes, repris de ce qu'on ferait pour comparer deux traitements :
//!
//! 1. **Un essai a une issue.** Chaque mesure d'aller-retour par un chemin (`fast` en envoie
//!    deux par seconde et par chemin) est un essai : à l'heure, ou pas (perdue, ou revenue
//!    plus de `LATE_MS` après le meilleur temps du chemin).
//! 2. **Une proportion a un intervalle.** D'un chemin on ne retient pas « 98 % à l'heure »
//!    mais l'intervalle de confiance à 95 % de cette proportion (intervalle de Wilson, qui
//!    reste juste pour peu d'essais et pour des proportions proches de 1). Peu d'essais :
//!    intervalle large. On range les chemins par la **borne basse** : un chemin n'est tenu
//!    pour fiable que dans la mesure où on l'a prouvé.
//! 3. **Une préférence demande une preuve.** Un chemin n'en écarte un autre que si leurs
//!    intervalles ne se recouvrent pas (`proven_better`). Sinon ils sont tenus pour égaux et
//!    l'ancienne règle s'applique (alterner, ou prendre le nettement plus rapide).
//!
//! Les essais anciens comptent de moins en moins (`HALF_LIFE`) : un chemin qui s'est remis
//! retrouve sa place, un chemin qui se dégrade la perd.
//!
//! Avant toute mesure, l'ordre vient du catalogue (`KNOWN`) : des critères notés une fois
//! pour chaque relais connu (`Relay`), dont deux sont des portes (`Relay::admitted`).

use std::cmp::Ordering;

/// Retard toléré sur l'aller-retour d'une mesure, au-dessus du meilleur temps du chemin :
/// la marge d'interpolation du jeu (8 pas à 256 par seconde). Au-delà, le paquet serait
/// arrivé trop tard pour servir.
pub const LATE_MS: f32 = 31.0;

/// Essais après lesquels un essai ne pèse plus que moitié (600 essais : 5 minutes à deux
/// mesures par seconde). Assez long pour voir 2 % de pertes, assez court pour oublier une
/// mauvaise passe.
pub const HALF_LIFE: f32 = 600.0;

/// En dessous, un chemin n'est ni préféré ni écarté sur sa fiabilité (10 secondes).
pub const MIN_TRIALS: f32 = 20.0;

/// Quantile de la loi normale pour un intervalle à 95 %.
const Z: f32 = 1.96;

/// Fiabilité mesurée d'un chemin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gauge {
    /// Essais à l'heure et essais, pondérés par leur âge.
    ok: f32,
    n: f32,
    /// Meilleur aller-retour récent du chemin (ms) : la référence du « à l'heure ».
    floor: Option<f32>,
}

impl Gauge {
    /// Une mesure est revenue en `rtt_ms`. Rend vrai si elle compte comme à l'heure.
    pub fn answered(&mut self, rtt_ms: f32) -> bool {
        // Le plancher suit le chemin : il remonte de 0,1 % par essai (un chemin qui
        // s'allonge finit par être jugé sur son nouveau temps), et retombe aussitôt.
        let floor = self.floor.map_or(rtt_ms, |f| (f * 1.001).min(rtt_ms));
        self.floor = Some(floor);
        let on_time = rtt_ms <= floor + LATE_MS;
        self.trial(on_time);
        on_time
    }

    /// Une mesure est restée sans réponse.
    pub fn lost(&mut self) {
        self.trial(false);
    }

    fn trial(&mut self, on_time: bool) {
        let keep = 0.5f32.powf(1.0 / HALF_LIFE);
        self.ok = self.ok * keep + if on_time { 1.0 } else { 0.0 };
        self.n = self.n * keep + 1.0;
    }

    /// Essais retenus (pondérés).
    pub fn trials(&self) -> f32 {
        self.n
    }

    /// Meilleur aller-retour récent (ms).
    pub fn floor(&self) -> Option<f32> {
        self.floor
    }

    /// Intervalle de confiance à 95 % de la part d'essais à l'heure (Wilson). Sans essai :
    /// (0, 1), on ne sait rien.
    pub fn bounds(&self) -> (f32, f32) {
        if self.n <= 0.0 {
            return (0.0, 1.0);
        }
        let n = self.n;
        let p = (self.ok / n).clamp(0.0, 1.0);
        let z2 = Z * Z;
        let mid = p + z2 / (2.0 * n);
        let half = Z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt();
        let den = 1.0 + z2 / n;
        (
            ((mid - half) / den).clamp(0.0, 1.0),
            ((mid + half) / den).clamp(0.0, 1.0),
        )
    }

    /// Borne basse de l'intervalle : ce qui est prouvé.
    pub fn proven(&self) -> f32 {
        self.bounds().0
    }
}

/// `a` est prouvé plus fiable que `b` : assez d'essais des deux côtés, et intervalles à
/// 95 % disjoints. La relation est un ordre strict : parmi plusieurs chemins, il en reste
/// toujours au moins un que personne ne bat.
pub fn proven_better(a: &Gauge, b: &Gauge) -> bool {
    a.n >= MIN_TRIALS && b.n >= MIN_TRIALS && a.bounds().0 > b.bounds().1
}

// ───────────────────────────── Catalogue : l'ordre avant toute mesure ─────────────────────────────

/// Ce que porte un relais.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Carries {
    /// Des datagrammes de bout en bout (UDP ou QUIC) : bon pour des ticks.
    Datagrams,
    /// Un flux (TCP, WebSocket) : un paquet perdu retarde tous les suivants. Secours.
    Stream,
}

/// Où en est un relais dans le jeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Le jeu sait s'en servir aujourd'hui.
    InGame,
    /// Dans les règles, pas encore branché : il lui faut un transport, souvent un compte.
    Candidate,
    /// Seulement si le jeu sort sur la plateforme du fournisseur.
    Conditional,
}

/// Un relais connu, noté une fois sur des critères qui ne dépendent pas de la mesure.
/// Chaque critère se vérifie sur pièce (voir `claude/registre-relais.md`).
#[derive(Clone, Copy, Debug)]
pub struct Relay {
    pub name: &'static str,
    pub carries: Carries,
    pub status: Status,
    /// Porte 1 : ce qui y passe est chiffré de bout en bout par nos clés ; le relais ne
    /// lit rien et ne peut rien forger.
    pub sealed: bool,
    /// Porte 2 : cet usage est dans les règles du service, et le relais ne fait pas de
    /// nos joueurs une sortie vers Internet pour des inconnus.
    pub allowed: bool,
    /// Nous le tenons nous-mêmes (machines ou code à nous) : personne ne peut le fermer.
    pub ours: bool,
    /// L'exploitant s'engage par écrit sur son maintien ou sa disponibilité.
    pub pledged: bool,
    /// Réservé aux essais par son exploitant : jamais pour les joueurs.
    pub trial_only: bool,
    /// Déjà mesuré par nous sans perte et dans la marge (une journée ne suffit pas à
    /// classer : voir la méthode).
    pub measured: bool,
}

impl Relay {
    /// Les deux portes. Un relais qui en manque une ne sert jamais, quelle que soit sa
    /// mesure.
    pub fn admitted(&self) -> bool {
        self.sealed && self.allowed
    }

    /// Peut porter les paquets des joueurs (pas seulement ceux d'un essai).
    pub fn for_players(&self) -> bool {
        self.admitted() && !self.trial_only
    }

    /// Rang avant toute mesure, du plus sûr au moins sûr. Dans l'ordre : porte des
    /// datagrammes, déjà dans le jeu, à nous, mesuré, engagement écrit.
    fn rank(&self) -> (Carries, bool, bool, bool, bool) {
        (
            self.carries,
            self.status != Status::InGame,
            !self.ours,
            !self.measured,
            !self.pledged,
        )
    }
}

const fn relay(name: &'static str, carries: Carries, status: Status) -> Relay {
    Relay {
        name,
        carries,
        status,
        sealed: true,
        allowed: true,
        ours: false,
        pledged: false,
        trial_only: false,
        measured: false,
    }
}

use Carries::{Datagrams, Stream};
use Status::{Candidate, Conditional, InGame};

/// Tous les relais retenus au 28 novembre 2026 (`claude/relais-elimination.md`,
/// `claude/relais-par-pays.md`). Ceux qui ont été écartés n'y sont pas.
pub const KNOWN: &[Relay] = &[
    // Dans le jeu.
    Relay {
        ours: true,
        ..relay("passeurs", Datagrams, InGame)
    },
    Relay {
        measured: true,
        ..relay("ExpressTURN", Datagrams, InGame)
    },
    Relay {
        ours: true,
        ..relay("coturn à nous", Datagrams, InGame)
    },
    Relay {
        ours: true,
        ..relay("iroh-relay à nous", Stream, InGame)
    },
    relay("relais publics d'iroh (n0)", Stream, InGame),
    // En lice, datagrammes.
    Relay {
        pledged: true,
        ..relay("TURN de Cloudflare", Datagrams, Candidate)
    },
    Relay {
        pledged: true,
        ..relay("SFU de Cloudflare", Datagrams, Candidate)
    },
    relay("MoQ de Cloudflare", Datagrams, Candidate),
    Relay {
        ours: true,
        ..relay("moq-relay à nous", Datagrams, Candidate)
    },
    relay("LiveKit Cloud", Datagrams, Candidate),
    Relay {
        pledged: true,
        ..relay("Epic Online Services", Datagrams, Candidate)
    },
    Relay {
        pledged: true,
        ..relay("Edgegap", Datagrams, Candidate)
    },
    relay("playit.gg", Datagrams, Candidate),
    relay("zrok", Datagrams, Candidate),
    relay("OpenP2P", Datagrams, Candidate),
    relay("EasyTier", Datagrams, Candidate),
    relay("Mycelium", Datagrams, Candidate),
    relay("Veilid", Datagrams, Candidate),
    relay("n2n / n3n", Datagrams, Candidate),
    // Pour les essais seulement, d'après leurs exploitants.
    Relay {
        trial_only: true,
        ..relay("relais d'essai de moq.dev", Datagrams, Candidate)
    },
    Relay {
        trial_only: true,
        ..relay("Open Relay", Datagrams, Candidate)
    },
    Relay {
        trial_only: true,
        ..relay("freeturn / freestun", Datagrams, Candidate)
    },
    Relay {
        trial_only: true,
        ..relay("SkyWay", Datagrams, Candidate)
    },
    // Sous condition.
    relay("Steam Datagram Relay", Datagrams, Conditional),
    relay("GOG Galaxy", Datagrams, Conditional),
    // Secours lents.
    relay("relais iroh payants de n0", Stream, Candidate),
    relay("NKN", Stream, Candidate),
    relay("Yggdrasil", Stream, Candidate),
    relay("Tox", Stream, Candidate),
];

/// Les relais admis pour les joueurs, du plus sûr au moins sûr avant toute mesure.
pub fn prior_order() -> Vec<&'static Relay> {
    let mut v: Vec<&Relay> = KNOWN.iter().filter(|r| r.for_players()).collect();
    v.sort_by(|a, b| a.rank().cmp(&b.rank()));
    v
}

/// Range deux chemins mesurés : le prouvé plus fiable d'abord ; sans preuve, égaux.
pub fn by_proof(a: &Gauge, b: &Gauge) -> Ordering {
    if proven_better(a, b) {
        Ordering::Less
    } else if proven_better(b, a) {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(g: &mut Gauge, n: usize, lose_every: usize) {
        for i in 0..n {
            if lose_every != 0 && i % lose_every == lose_every - 1 {
                g.lost();
            } else {
                g.answered(30.0);
            }
        }
    }

    #[test]
    fn nothing_measured_proves_nothing() {
        let g = Gauge::default();
        assert_eq!(g.bounds(), (0.0, 1.0));
        assert!(!proven_better(&g, &g));
    }

    #[test]
    fn a_perfect_path_is_only_as_proven_as_its_trials() {
        // Aucune perte : la borne basse vaut n / (n + z²), elle monte avec les essais.
        let mut g = Gauge::default();
        run(&mut g, 30, 0);
        let few = g.proven();
        assert!((0.85..0.91).contains(&few), "30 essais : {few}");
        run(&mut g, 3000, 0);
        let many = g.proven();
        assert!(many > 0.99 && many > few, "3000 essais : {many}");
        assert_eq!(g.bounds().1, 1.0);
    }

    #[test]
    fn a_lossy_path_is_proven_worse_within_a_minute() {
        // Un chemin sans perte et un chemin qui perd une mesure sur cinq : à deux mesures
        // par seconde, la preuve vient en moins d'une minute, pas en dix secondes.
        let (mut good, mut bad) = (Gauge::default(), Gauge::default());
        run(&mut good, 20, 0);
        run(&mut bad, 20, 5);
        assert!(!proven_better(&good, &bad), "20 essais ne prouvent rien");
        run(&mut good, 100, 0);
        run(&mut bad, 100, 5);
        assert!(proven_better(&good, &bad));
        assert!(!proven_better(&bad, &good));
        assert_eq!(by_proof(&good, &bad), Ordering::Less);
    }

    #[test]
    fn two_percent_of_losses_take_minutes_to_prove() {
        let (mut good, mut bad) = (Gauge::default(), Gauge::default());
        run(&mut good, 120, 0);
        run(&mut bad, 120, 50);
        assert_eq!(
            by_proof(&good, &bad),
            Ordering::Equal,
            "une minute ne suffit pas"
        );
        run(&mut good, 3000, 0);
        run(&mut bad, 3000, 50);
        assert!(proven_better(&good, &bad));
    }

    #[test]
    fn a_late_answer_is_a_failed_trial() {
        let mut g = Gauge::default();
        assert!(g.answered(30.0));
        assert!(g.answered(30.0 + LATE_MS - 1.0));
        assert!(!g.answered(30.0 + LATE_MS + 5.0));
        // Un chemin durablement plus long finit par être jugé sur son nouveau temps.
        let mut on_time = false;
        for _ in 0..2000 {
            on_time = g.answered(80.0);
        }
        assert!(on_time);
        // Et un meilleur temps redevient aussitôt la référence.
        g.answered(20.0);
        assert_eq!(g.floor(), Some(20.0));
    }

    #[test]
    fn an_old_bad_spell_is_forgotten() {
        let mut g = Gauge::default();
        run(&mut g, 200, 2);
        let before = g.proven();
        run(&mut g, 6000, 0);
        assert!(g.proven() > 0.99 && before < 0.6);
    }

    #[test]
    fn the_catalogue_puts_what_is_ours_and_in_the_game_first() {
        let order = prior_order();
        assert_eq!(order[0].name, "passeurs");
        // Tout ce qui porte des datagrammes passe avant tout ce qui porte un flux.
        let first_stream = order.iter().position(|r| r.carries == Stream).unwrap();
        assert!(order[first_stream..].iter().all(|r| r.carries == Stream));
        // Ce que le jeu sait déjà faire passe avant ce qui reste à brancher.
        let turn = order.iter().position(|r| r.name == "ExpressTURN").unwrap();
        let cf = order
            .iter()
            .position(|r| r.name == "TURN de Cloudflare")
            .unwrap();
        assert!(turn < cf);
        // Les relais d'essai ne sont jamais proposés aux joueurs.
        assert!(order.iter().all(|r| !r.trial_only));
        assert!(KNOWN.iter().any(|r| r.trial_only));
        // Pas de doublon.
        let mut names: Vec<_> = KNOWN.iter().map(|r| r.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), KNOWN.len());
    }

    #[test]
    fn a_relay_that_fails_a_gate_is_never_admitted() {
        let exit = Relay {
            allowed: false,
            measured: true,
            ours: true,
            ..relay("x", Datagrams, InGame)
        };
        assert!(!exit.admitted() && !exit.for_players());
    }
}
