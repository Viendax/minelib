//! (v472) Le profil NVIDIA du jeu, écrit tout seul au lancement.
//!
//! « Profil nvidia pour pc fix, déjà vu que tu as dit que mon pc en avait encore sous le capot
//! […] et le reste je veux le voir dans mes fps » (Viendax, 7 décembre) ; puis, à « quand le jeu
//! le demande-t-il ? » : « tout seul au lancement » (seulement s'il trouve une limite du pilote ;
//! une seule fois, et plus jamais s'il refuse).
//!
//! Sur son PC fixe, les réglages généraux du pilote NVIDIA limitent tous les programmes à 144
//! images par seconde, et le jeu n'y avait pas de profil à lui : 144 tout le temps, la carte à
//! moitié. Au lancement, une fois le pilote lu (`minelib_render::pilote::last`, par le rendu),
//! si ces réglages brident le jeu (`Reading::limited`) et que ce n'a jamais été fait
//! (`profil_nvidia` vide dans `options.txt`), le jeu écrit son propre profil
//! (`pilote::write_profile` : « Minelib », pour `minelib.exe`, sans limite d'images, la
//! synchronisation au choix du jeu) : d'abord tel quel ; si le pilote veut les droits
//! d'administrateur, le jeu se relance élevé pour ça seulement (`--profil-nvidia`, la fenêtre
//! administrateur de Windows, comme le contrôle parental). Le pilote prend un profil au lancement
//! d'un programme : celui-ci compte à partir du lancement suivant.
//!
//! Sécurité : le jeu relancé élevé ne fait que ça (ses arguments vérifiés : exactement
//! `--profil-nvidia`), ne lit rien du jeu ni du réseau, et ne prend `nvapi64.dll` que dans le
//! dossier système de Windows. Rien ne change pour les autres programmes du PC ; un profil que le
//! joueur s'est fait pour le jeu n'est jamais touché ; « Non » dans la fenêtre de Windows, et le
//! jeu ne redemande plus jamais.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use minelib_render::pilote::{self, Reading, WriteError};

/// L'argument du jeu relancé élevé (`aide`).
pub const ARG: &str = "--profil-nvidia";

/// États gardés dans `options.txt` (`Options::nvidia_profile`, voir
/// `minelib_assets::NVIDIA_PROFILE_STATES`).
pub const ECRIT: &str = "ecrit";
pub const REFUSE: &str = "refuse";
pub const ECHEC: &str = "echec";

/// La lecture du pilote attendue au plus tant après le lancement (sans pilote NVIDIA, elle ne
/// vient jamais) : plus rien à faire ensuite.
const WAIT: Duration = Duration::from_secs(60);

/// Ce qu'a donné l'écriture du profil.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Écrit (`elevated` : avec la fenêtre administrateur de Windows).
    Written { elevated: bool },
    /// Le programme avait déjà un profil : gardé tel quel.
    AlreadyOwn,
    /// « Non » dans la fenêtre administrateur de Windows (seulement sous Windows).
    #[cfg_attr(not(windows), allow(dead_code))]
    Refused,
    /// Le pilote (ou Windows) l'a refusé : pourquoi.
    Failed(String),
}

impl Outcome {
    /// L'état à garder dans `options.txt` : jamais redemandé ensuite, quoi qu'il soit arrivé.
    pub fn state(&self) -> &'static str {
        match self {
            Outcome::Written { .. } | Outcome::AlreadyOwn => ECRIT,
            Outcome::Refused => REFUSE,
            Outcome::Failed(_) => ECHEC,
        }
    }

    /// La ligne du journal.
    pub fn log_line(&self) -> String {
        match self {
            Outcome::Written { elevated } => format!(
                "pilote NVIDIA : profil du jeu écrit (« {} », pour {} : pas de limite d'images, la \
                 synchronisation au choix du jeu{}) ; le pilote le prend au prochain lancement du jeu",
                pilote::PROFILE,
                pilote::EXE,
                if *elevated { " ; avec la fenêtre administrateur de Windows" } else { "" }
            ),
            Outcome::AlreadyOwn => format!(
                "pilote NVIDIA : {} a déjà un profil, gardé tel quel",
                pilote::EXE
            ),
            Outcome::Refused => "pilote NVIDIA : profil du jeu refusé dans la fenêtre \
                                 administrateur de Windows ; le jeu ne le redemandera plus"
                .into(),
            Outcome::Failed(why) => {
                format!("pilote NVIDIA : profil du jeu pas écrit : {why} ; pas redemandé")
            }
        }
    }

    /// Le message pour le joueur (rien pour un profil déjà là).
    pub fn message(&self) -> Option<String> {
        match self {
            Outcome::Written { .. } => Some(
                "Profil NVIDIA du jeu écrit : plus de limite d'images ni de déchirure forcée par \
                 le pilote, dès le prochain lancement."
                    .into(),
            ),
            Outcome::AlreadyOwn => None,
            Outcome::Refused => Some(
                "Profil NVIDIA refusé : le pilote garde ses réglages généraux (le jeu ne le \
                 redemandera plus)."
                    .into(),
            ),
            Outcome::Failed(_) => {
                Some("Profil NVIDIA du jeu : le pilote l'a refusé (voir le journal).".into())
            }
        }
    }
}

/// Faut-il l'écrire ? Jamais fait (`state` vide), les réglages généraux du pilote brident le
/// jeu, et c'est bien `minelib.exe` qui tourne (pas une copie renommée pour un essai : le profil
/// couvre ce nom-là). (v496) Ou ils coupent ses images en deux (`Reading::tears` : la
/// synchronisation coupée de force) alors que le joueur veut des images entières (`tear_free` :
/// le réglage « Image sans déchirure »).
pub fn wanted(state: &str, reading: &Reading, exe_name: &str, tear_free: bool) -> bool {
    state.is_empty()
        && (reading.limited() || (tear_free && reading.tears()))
        && exe_name.eq_ignore_ascii_case(pilote::EXE)
}

/// Le profil au lancement, regardé à chaque image (`poll`).
pub struct Profile {
    started: Instant,
    /// Décidé pour ce lancement (écrit, ou rien à faire).
    decided: bool,
    rx: Option<Receiver<Outcome>>,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            decided: false,
            rx: None,
        }
    }
}

impl Profile {
    /// À chaque image (`state` : `Options::nvidia_profile`) : l'issue, une fois l'écriture
    /// finie. L'état à garder (`Outcome::state`), la ligne du journal et le message pour le
    /// joueur viennent d'elle.
    /// (v496) `tear_free` : le réglage « Image sans déchirure » du joueur.
    pub fn poll(&mut self, state: &str, tear_free: bool) -> Option<Outcome> {
        if !self.decided {
            if let Some(reading) = pilote::last() {
                self.decided = true;
                let exe = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                if wanted(state, reading, &exe, tear_free) {
                    log::info!(
                        "pilote NVIDIA : ses réglages généraux {} ce jeu, qui n'a pas de profil \
                         à lui : il écrit le sien (« {} », pour {} : pas de limite d'images, la \
                         synchronisation au choix du jeu)",
                        if reading.limited() {
                            "brident"
                        } else {
                            "coupent en deux les images de"
                        },
                        pilote::PROFILE,
                        pilote::EXE
                    );
                    self.rx = Some(spawn());
                }
            } else if self.started.elapsed() > WAIT {
                self.decided = true;
            }
        }
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(o) => {
                self.rx = None;
                Some(o)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                Some(Outcome::Failed("le fil d'écriture s'est arrêté".into()))
            }
        }
    }
}

/// Écrit le profil sur un fil à part (la fenêtre de Windows attend la réponse du joueur).
fn spawn() -> Receiver<Outcome> {
    let (tx, rx) = std::sync::mpsc::channel();
    // Sans fil (jamais vu) : `tx` part avec la fermeture refusée, `poll` le voit (`Failed`).
    let _ = std::thread::Builder::new()
        .name("profil NVIDIA".into())
        .spawn(move || {
            let _ = tx.send(write());
        });
    rx
}

/// Le profil écrit tel quel ; si le pilote veut les droits d'administrateur, par le jeu relancé
/// élevé.
fn write() -> Outcome {
    match pilote::write_profile() {
        Ok(true) => Outcome::Written { elevated: false },
        Ok(false) => Outcome::AlreadyOwn,
        Err(e) if e.needs_admin() => {
            log::info!(
                "pilote NVIDIA : profil du jeu : {e} sans droits d'administrateur ; demandé à Windows"
            );
            elevated()
        }
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

#[cfg(windows)]
fn elevated() -> Outcome {
    match crate::parental::win::lancer_eleve(ARG) {
        Ok(code) => from_exit(code),
        Err(e) if e == crate::parental::REFUS_FENETRE => Outcome::Refused,
        Err(e) => Outcome::Failed(e),
    }
}

#[cfg(not(windows))]
fn elevated() -> Outcome {
    Outcome::Failed("pas sous Windows".into())
}

/// Le jeu relancé élevé par `elevated` (`--profil-nvidia`, rien d'autre) : écrit le profil et
/// rend son code de sortie (`exit_code`). `None` : ce n'est pas ce lancement-là.
pub fn aide(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some(ARG) {
        return None;
    }
    if args.len() != 2 {
        return Some(3);
    }
    Some(exit_code(pilote::write_profile()))
}

/// Code de sortie du jeu élevé : 0 écrit ; 1 le programme avait déjà un profil ; 2 pas de
/// pilote NVIDIA ; 3 demande invalide ; 1000 + n : refusé par le pilote (code −n de NVAPI).
fn exit_code(r: Result<bool, WriteError>) -> i32 {
    match r {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(WriteError::NoDriver) => 2,
        Err(WriteError::Refused(_, st)) => 1000 + st.unsigned_abs().min(1_000_000) as i32,
    }
}

/// L'issue d'après le code de sortie du jeu élevé (`exit_code`).
#[cfg_attr(not(windows), allow(dead_code))]
fn from_exit(code: u32) -> Outcome {
    match code {
        0 => Outcome::Written { elevated: true },
        1 => Outcome::AlreadyOwn,
        2 => Outcome::Failed("pas de pilote NVIDIA pour le jeu élevé".into()),
        3 => Outcome::Failed("demande refusée par le jeu élevé".into()),
        c if c > 1000 => Outcome::Failed(format!(
            "refusé par le pilote, même avec les droits d'administrateur (NVAPI -{})",
            c - 1000
        )),
        c => Outcome::Failed(format!("le jeu élevé a rendu {c}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v472) « Tout seul au lancement » : seulement quand les réglages généraux brident le
    /// jeu, jamais fait, et pour `minelib.exe` ; l'état gardé fait qu'il n'est jamais redemandé,
    /// quoi qu'il soit arrivé ; le jeu relancé élevé ne fait que ça, avec exactement son
    /// argument.
    #[test]
    fn the_profile_is_written_once_when_the_driver_holds_the_game() {
        // Son PC fixe : la limite d'images de 144 dans les réglages généraux.
        let limited = Reading {
            own: false,
            read: vec![(0x1083_5002, 144, 0)],
            line: String::new(),
        };
        assert!(wanted("", &limited, "minelib.exe", true));
        assert!(wanted("", &limited, "MINELIB.EXE", false));
        // Déjà fait, refusé, échoué : plus jamais.
        for state in [ECRIT, REFUSE, ECHEC] {
            assert!(!wanted(state, &limited, "minelib.exe", true), "{state}");
        }
        // Une copie renommée (un essai) : rien.
        assert!(!wanted("", &limited, "minelib_v470.exe", true));
        // Le profil de son joueur, ou rien qui limite : rien.
        assert!(!wanted(
            "",
            &Reading {
                own: true,
                ..limited.clone()
            },
            "minelib.exe",
            true
        ));
        assert!(!wanted("", &Reading::default(), "minelib.exe", true));
        // (v496) La synchronisation coupée de force dans les réglages généraux, sans limite
        // d'images : rien ne bride le jeu, mais ses images sont coupées en deux. Avec « Image
        // sans déchirure » : le profil ; réglage coupé (le joueur accepte les déchirures) : rien.
        let tears = Reading {
            own: false,
            read: vec![(0x00a8_79cf, 0x0841_6747, 0), (0x1083_5002, 0, 3)],
            line: String::new(),
        };
        assert!(!tears.limited() && tears.tears());
        assert!(wanted("", &tears, "minelib.exe", true));
        assert!(!wanted("", &tears, "minelib.exe", false));
        assert!(!wanted(REFUSE, &tears, "minelib.exe", true));
        // L'état gardé : écrit (ou déjà là), refusé, échoué ; tous valides dans `options.txt`.
        let outcomes = [
            Outcome::Written { elevated: true },
            Outcome::Written { elevated: false },
            Outcome::AlreadyOwn,
            Outcome::Refused,
            Outcome::Failed("x".into()),
        ];
        let states: Vec<_> = outcomes.iter().map(Outcome::state).collect();
        assert_eq!(states, [ECRIT, ECRIT, ECRIT, REFUSE, ECHEC]);
        for s in states {
            assert!(minelib_assets::NVIDIA_PROFILE_STATES.contains(&s));
        }
        // Le joueur le sait ; pas pour un profil déjà là.
        assert!(Outcome::Written { elevated: true }
            .message()
            .unwrap()
            .contains("prochain lancement"));
        assert!(Outcome::Refused
            .message()
            .unwrap()
            .contains("ne le redemandera plus"));
        assert_eq!(Outcome::AlreadyOwn.message(), None);
        assert!(Outcome::Written { elevated: true }
            .log_line()
            .contains("avec la fenêtre administrateur de Windows"));
        // Le jeu relancé élevé : son argument, seul ; autre chose, ce n'est pas lui.
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(aide(&args(&["minelib.exe"])), None);
        assert_eq!(
            aide(&args(&["minelib.exe", "--controle-parental", "preuve"])),
            None
        );
        assert_eq!(aide(&args(&["minelib.exe", ARG, "en plus"])), Some(3));
        // Hors de Windows, pas de pilote : 2.
        #[cfg(not(windows))]
        assert_eq!(aide(&args(&["minelib.exe", ARG])), Some(2));
        // Ses codes, et ce qu'ils disent.
        assert_eq!(exit_code(Ok(true)), 0);
        assert_eq!(exit_code(Ok(false)), 1);
        assert_eq!(exit_code(Err(WriteError::NoDriver)), 2);
        assert_eq!(
            exit_code(Err(WriteError::Refused("enregistrement", -137))),
            1137
        );
        assert_eq!(from_exit(0), Outcome::Written { elevated: true });
        assert_eq!(from_exit(1), Outcome::AlreadyOwn);
        assert!(matches!(from_exit(1137), Outcome::Failed(w) if w.contains("NVAPI -137")));
        // Sans pilote lu (hors de Windows, ou pas de carte NVIDIA) : rien ne se passe.
        let mut p = Profile::default();
        assert_eq!(p.poll("", true), None);
    }
}
