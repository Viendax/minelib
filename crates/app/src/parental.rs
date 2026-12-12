//! (v370) Contrôle parental et scolaire : le contenu du jeu par paliers d'âge, et le code qui
//! les verrouille sur ce PC.
//!
//! Demandes du propriétaire (28/11/2026, 18 h 31 – 18 h 41) : « laisser le jeu en tout public
//! et bloquer […] si on met un code contrôle parental ou éducation qui bloque les
//! fonctionnalités +18 du jeu comme la télé » ; « les paramètres avancés doivent être
//! verrouillés par le code et le code se configure par les paramètres avancés » ; « on doit
//! pouvoir demander la preuve de permission administrateur à la place du code en cas
//! d'oubli ». Ses choix : tout public par défaut, bloquer « ce qui ne passerait pas à coup sûr
//! en tout public », des paliers (tout public, 12 ans, 18 ans), le code gardé sur la machine
//! et protégé.
//!
//! - **Tout public** (une option) : la construction, sans gore (ni L'Évidé, ni sang, ni morts
//!   qui fondent) ; les écrans en liste blanche (YouTube en mode restreint strict, SafeSearch,
//!   la liste « enfants » de l'UT1, Vikidia, la NASA), sans compte Google, dans une session du
//!   navigateur à part (pas celle où un adulte se serait connecté).
//! - **12 ans et plus** (par défaut depuis la v379 : « le jeu est interdit aux moins de 12 ans
//!   par défaut, tout public est une option ») : en plus, le mode FPS (sans sang), et (v379)
//!   la connexion à un compte Google sur les écrans (« si 12 et plus peuvent se connecter sur
//!   YouTube, fais-le ») : YouTube l'ouvre dès 13 ans, plus jeune avec l'accord d'un parent ;
//!   en France on gère son compte seul à 15 ans, avant c'est un compte supervisé par un parent
//!   (Family Link). Google applique lui-même ses règles d'âge ; les écrans restent en liste
//!   blanche et en mode restreint strict, dans leur propre session.
//! - **18 ans et plus** : tout (le web ouvert sauf les interdits, YouTube sans mode restreint,
//!   L'Évidé, le sang).
//!
//! Le palier se choisit dans Paramètres avancés (`palier=` dans `options.txt`) ; le monter
//! demande de confirmer son âge. Un code de contrôle parental ou scolaire borne le palier et
//! verrouille les paramètres avancés. Il est gardé dans le registre de la machine
//! (`HKLM\SOFTWARE\Policies\minelib\Comptes\<SID du compte Windows>` : `Code`, `Palier`), que
//! seul un administrateur peut écrire : le poser, le changer ou l'enlever passe par la fenêtre
//! administrateur de Windows (le jeu se relance lui-même élevé : `--controle-parental`), et un
//! enfant sur un compte standard ne peut ni l'effacer ni s'en défaire en supprimant les
//! réglages du jeu. Une école peut aussi poser `Palier` (et `Code`) directement sous
//! `HKLM\SOFTWARE\Policies\minelib`, pour tous les comptes du PC (stratégie de groupe).
//! Code oublié : la même fenêtre administrateur ouvre les paramètres à sa place.
//!
//! (v382, 29/11) « Si on n'est pas sur une session admin, on ne peut pas configurer le contrôle
//! parental sans une vérification de privilège » (3 h 44), puis (4 h 04) « on peut passer de
//! 12 ans et plus par défaut à tout public dans les deux sens et sans privilège tant que le code
//! de contrôle parental n'a pas été défini » et « 12 ans et plus est bien par défaut ». Donc :
//! 12 ans par défaut partout ; tout public ⇄ 12 ans librement, sans question, tant qu'aucun
//! code n'est posé (avec un code, la page elle-même demande le code) ; sur un compte Windows
//! **standard** (`Verrous::standard`), 18 ans demande la fenêtre administrateur de Windows
//! (`Demande::Autoriser` : la valeur `Palier` du compte dans le registre de la machine, sans
//! code), comme poser, changer ou enlever un code ; sur un compte administrateur, 18 ans se
//! confirme (son âge).
//!
//! Limites : un enfant administrateur de son PC passe la fenêtre de Windows d'un clic ; le code
//! (haché, PBKDF2-SHA256) se lit dans le registre, et un code court se devine hors du jeu (6
//! chiffres ou plus conseillés). Le jeu ne contourne jamais ce que posent la machine ou le
//! réseau (comptes enfants de Windows, filtres d'une école).

use std::sync::atomic::{AtomicU8, Ordering};

/// L'argument du jeu relancé élevé (`aide`).
pub const ARG: &str = "--controle-parental";

/// Palier du contenu, du plus sûr au plus libre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Palier {
    /// Une option : la construction sans gore, les écrans filtrés, sans compte.
    ToutPublic,
    /// (v379) Par défaut. En plus : le mode FPS, sans sang ; un compte Google sur les écrans.
    #[default]
    Douze,
    /// Tout.
    DixHuit,
}

impl Palier {
    pub const TOUS: [Palier; 3] = [Palier::ToutPublic, Palier::Douze, Palier::DixHuit];

    /// Son nom dans `options.txt` et dans le registre.
    pub fn nom(self) -> &'static str {
        match self {
            Palier::ToutPublic => "tout_public",
            Palier::Douze => "12",
            Palier::DixHuit => "18",
        }
    }

    pub fn from_nom(s: &str) -> Option<Palier> {
        match s.trim().to_ascii_lowercase().as_str() {
            "tout_public" | "tout public" | "toutpublic" | "0" => Some(Palier::ToutPublic),
            "12" => Some(Palier::Douze),
            "18" => Some(Palier::DixHuit),
            _ => None,
        }
    }

    pub fn libelle(self) -> &'static str {
        match self {
            Palier::ToutPublic => "Tout public",
            Palier::Douze => "12 ans et plus",
            Palier::DixHuit => "18 ans et plus",
        }
    }

    /// (v379) Son nom court (les trois côte à côte du formulaire du code).
    pub fn court(self) -> &'static str {
        match self {
            Palier::ToutPublic => "Tout public",
            Palier::Douze => "12 ans",
            Palier::DixHuit => "18 ans",
        }
    }

    /// (v379) Ce qu'il ouvre, en une ligne (la liste des paramètres avancés).
    pub fn detail(self) -> &'static str {
        match self {
            Palier::ToutPublic => {
                "La construction sans gore ; les écrans sur des sites pour enfants, sans compte."
            }
            Palier::Douze => {
                "En plus : le mode FPS sans sang ; YouTube en mode restreint, avec un compte Google."
            }
            Palier::DixHuit => "Tout : L'Évidé, le sang, les écrans sur le web ouvert.",
        }
    }

    /// L'âge qu'il faut avoir (0 : aucun).
    pub fn age(self) -> u8 {
        match self {
            Palier::ToutPublic => 0,
            Palier::Douze => 12,
            Palier::DixHuit => 18,
        }
    }

    fn from_u8(v: u8) -> Option<Palier> {
        Palier::TOUS.get(usize::from(v)).copied()
    }

    /// (v495) Le palier d'un joueur de cet âge (la question du premier lancement) : tout
    /// public avant 12 ans, puis 12 ans et plus, puis 18 ans et plus.
    pub fn pour_age(age: u32) -> Palier {
        if age >= 18 {
            Palier::DixHuit
        } else if age >= 12 {
            Palier::Douze
        } else {
            Palier::ToutPublic
        }
    }
}

/// Le palier en vigueur (celui choisi, borné par le verrou) : lu partout dans le jeu. (v379) 12
/// ans avant d'être réglé, comme le défaut.
static EFFECTIF: AtomicU8 = AtomicU8::new(Palier::Douze as u8);
/// Le palier le plus haut que permet le verrou de ce PC (255 : pas de verrou).
static VERROU_MAX: AtomicU8 = AtomicU8::new(u8::MAX);
/// (v382) Ce compte Windows est standard et aucun administrateur ne lui a permis plus que 12
/// ans (`Verrous::max`) : le mot du refus le dit.
static BORNE_STANDARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn effectif() -> Palier {
    #[cfg(test)]
    {
        // Essais : tout ouvert (ils datent du jeu 18+), sauf le palier choisi par l'essai
        // lui-même (`essai`), pour son fil seulement.
        ESSAI.with(|c| c.get()).unwrap_or(Palier::DixHuit)
    }
    #[cfg(not(test))]
    {
        Palier::from_u8(EFFECTIF.load(Ordering::Relaxed)).unwrap_or_default()
    }
}

#[cfg(test)]
thread_local! {
    static ESSAI: std::cell::Cell<Option<Palier>> = const { std::cell::Cell::new(None) };
}

/// Essais : le palier en vigueur pour ce fil (`None` : tout ouvert).
#[cfg(test)]
pub fn essai(p: Option<Palier>) {
    ESSAI.with(|c| c.set(p));
}

/// Le gore : L'Évidé (qui mange la chair jusqu'aux organes), le sang, les morts qui fondent.
pub fn gore() -> bool {
    effectif() >= Palier::DixHuit
}

/// Le mode FPS (des armes contre des joueurs).
pub fn fps() -> bool {
    effectif() >= Palier::Douze
}

/// Les écrans sur le web ouvert (liste noire), YouTube sans mode restreint.
pub fn web_ouvert() -> bool {
    effectif() >= Palier::DixHuit
}

/// (v379) La connexion à un compte Google (YouTube) sur les écrans : 12 ans et plus.
pub fn compte() -> bool {
    effectif() >= Palier::Douze
}

/// (v379) Le palier par défaut passe de tout public à 12 ans : un `palier=tout_public` écrit par
/// les v370 à v378 (leur défaut, jamais vraiment choisi) devient 12 ans, une seule fois (la
/// marque `contenu-v379` dans le dossier du jeu). Un contrôle parental borne toujours le
/// palier. Rend vrai s'il a changé (les options sont à enregistrer).
pub fn migrer_v379(palier: &mut String, dossier: &std::path::Path) -> bool {
    let marque = dossier.join("contenu-v379");
    if marque.exists() {
        return false;
    }
    let _ = std::fs::write(&marque, "palier par défaut : 12 ans\n");
    if palier.as_str() == Palier::ToutPublic.nom() {
        *palier = Palier::Douze.nom().to_string();
        return true;
    }
    false
}

/// Le palier le plus haut permis par le verrou de ce PC, s'il y en a un.
pub fn verrou_max() -> Option<Palier> {
    Palier::from_u8(VERROU_MAX.load(Ordering::Relaxed))
}

/// Le mot dit au joueur quand `quoi` lui est fermé (il faut le palier `besoin`).
pub fn refus(quoi: &str, besoin: Palier) -> String {
    refus_avec(
        quoi,
        besoin,
        verrou_max(),
        BORNE_STANDARD.load(Ordering::Relaxed),
    )
}

fn refus_avec(quoi: &str, besoin: Palier, verrou: Option<Palier>, standard: bool) -> String {
    if verrou.is_some_and(|m| m < besoin) && standard {
        format!(
            "{quoi} : {} ans et plus. Sur ce compte Windows standard, un administrateur de ce PC doit le permettre (Paramètres → Paramètres avancés → Contenu du jeu).",
            besoin.age()
        )
    } else if verrou.is_some_and(|m| m < besoin) {
        format!("{quoi} : bloqué par le contrôle parental de ce PC.")
    } else {
        format!(
            "{quoi} : {} ans et plus. À choisir dans Paramètres → Paramètres avancés → Contenu du jeu.",
            besoin.age()
        )
    }
}

/// Un verrou de contrôle parental ou scolaire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verrou {
    /// Le code, haché (`hacher`) ; aucun : seul un administrateur ouvre les paramètres.
    pub code: Option<String>,
    /// Le palier le plus haut permis.
    pub max: Palier,
}

/// Les verrous de ce PC pour ce compte : celui du compte (posé dans le jeu) et celui de la
/// machine (tous les comptes : une école, par stratégie de groupe).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verrous {
    pub compte: Option<Verrou>,
    pub machine: Option<Verrou>,
    /// (v382) Le compte Windows qui fait tourner le jeu n'est pas administrateur : sans rien
    /// pour lui dans le registre de la machine, 12 ans au plus (18 ans demande un
    /// administrateur).
    pub standard: bool,
}

impl Verrous {
    /// Les paramètres avancés sont verrouillés : un code sur ce compte, ou le verrou de la
    /// machine (une école ; sans code, seul un administrateur les ouvre). (v382) Ce qu'un
    /// administrateur a permis à un compte standard, sans code, borne le palier sans
    /// verrouiller la page.
    pub fn actif(&self) -> bool {
        self.compte.as_ref().is_some_and(|v| v.code.is_some()) || self.machine.is_some()
    }

    /// (v382) Compte standard sans rien permis par un administrateur : 12 ans au plus.
    pub fn borne_standard(&self) -> bool {
        self.standard && self.compte.is_none()
    }

    /// Le palier le plus haut permis (le plus strict des verrous ; 12 ans sur un compte
    /// standard sans rien de permis).
    pub fn max(&self) -> Option<Palier> {
        [
            self.compte.as_ref().map(|v| v.max),
            self.machine.as_ref().map(|v| v.max),
            self.borne_standard().then_some(Palier::Douze),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Ce code ouvre-t-il les paramètres (le code d'un des verrous) ?
    pub fn accepte(&self, code: &str) -> bool {
        [&self.compte, &self.machine]
            .into_iter()
            .flatten()
            .filter_map(|v| v.code.as_deref())
            .any(|g| verifier(code, g))
    }
}

/// Le palier en vigueur : celui choisi, borné par les verrous.
pub fn borne(choisi: Palier, v: &Verrous) -> Palier {
    v.max().map_or(choisi, |m| choisi.min(m))
}

/// Met en vigueur le palier choisi, borné par les verrous ; rend celui en vigueur.
pub fn appliquer(choisi: Palier, v: &Verrous) -> Palier {
    let p = borne(choisi, v);
    EFFECTIF.store(p as u8, Ordering::Relaxed);
    VERROU_MAX.store(v.max().map_or(u8::MAX, |m| m as u8), Ordering::Relaxed);
    BORNE_STANDARD.store(v.borne_standard(), Ordering::Relaxed);
    p
}

/// Les verrous de ce PC pour ce compte (le registre de la machine ; hors de Windows, un
/// fichier du dossier du jeu, pour les essais).
pub fn lire() -> Verrous {
    #[cfg(windows)]
    {
        win::lire()
    }
    #[cfg(not(windows))]
    {
        fichier::lire()
    }
}

// ---------------------------------------------------------------- le code

/// Tours de PBKDF2 (un dixième de seconde environ par essai).
const TOURS: u32 = 120_000;

/// Un code : de 4 à 8 chiffres.
pub fn code_valide(code: &str) -> bool {
    (4..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit())
}

/// Le code haché pour être gardé : `pbkdf2-sha256$<tours>$<sel>$<empreinte>` (hexadécimal).
pub fn hacher(code: &str) -> String {
    let sel: [u8; 16] = rand::random();
    hacher_avec(code, &sel, TOURS)
}

fn hacher_avec(code: &str, sel: &[u8], tours: u32) -> String {
    format!(
        "pbkdf2-sha256${tours}${}${}",
        hex(sel),
        hex(&pbkdf2(code.as_bytes(), sel, tours))
    )
}

/// Ce code est-il celui qui a donné `garde` (`hacher`) ?
pub fn verifier(code: &str, garde: &str) -> bool {
    let Some((tours, sel, empreinte)) = lire_garde(garde) else {
        return false;
    };
    let calcul = pbkdf2(code.as_bytes(), &sel, tours);
    // Comparé en entier, quel que soit le premier octet qui diffère.
    calcul
        .iter()
        .zip(&empreinte)
        .fold(0u8, |a, (x, y)| a | (x ^ y))
        == 0
}

/// `garde` a-t-il la forme d'un code haché (`hacher`) ?
pub fn garde_valide(garde: &str) -> bool {
    lire_garde(garde).is_some()
}

fn lire_garde(garde: &str) -> Option<(u32, Vec<u8>, Vec<u8>)> {
    let mut p = garde.split('$');
    if p.next()? != "pbkdf2-sha256" {
        return None;
    }
    let tours: u32 = p.next()?.parse().ok()?;
    let sel = unhex(p.next()?)?;
    let empreinte = unhex(p.next()?)?;
    if p.next().is_some()
        || !(1_000..=10_000_000).contains(&tours)
        || sel.len() != 16
        || empreinte.len() != 32
    {
        return None;
    }
    Some((tours, sel, empreinte))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// PBKDF2 avec HMAC-SHA256, un bloc de 32 octets (RFC 8018).
fn pbkdf2(mot: &[u8], sel: &[u8], tours: u32) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut cle = [0u8; 64];
    if mot.len() > 64 {
        cle[..32].copy_from_slice(&Sha256::digest(mot));
    } else {
        cle[..mot.len()].copy_from_slice(mot);
    }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= cle[i];
        opad[i] ^= cle[i];
    }
    // Les deux débuts du HMAC, calculés une fois.
    let dedans = Sha256::new().chain_update(ipad);
    let dehors = Sha256::new().chain_update(opad);
    let hmac = |m: &[u8]| -> [u8; 32] {
        let i = dedans.clone().chain_update(m).finalize();
        dehors.clone().chain_update(i).finalize().into()
    };
    let mut u = {
        let mut m = sel.to_vec();
        m.extend_from_slice(&1u32.to_be_bytes());
        hmac(&m)
    };
    let mut t = u;
    for _ in 1..tours {
        u = hmac(&u);
        for (a, b) in t.iter_mut().zip(&u) {
            *a ^= b;
        }
    }
    t
}

// ---------------------------------------------------------------- l'administrateur

/// Ce que l'administrateur de Windows autorise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Demande {
    /// Poser (ou remplacer) le verrou de ce compte : le palier le plus haut et le code haché.
    Poser { max: Palier, garde: String },
    /// L'enlever.
    Enlever,
    /// Seulement prouver qu'un administrateur est là (code oublié).
    Preuve,
    /// (v382) Un administrateur permet ce palier à ce compte Windows (standard), sans code :
    /// la valeur `Palier` de son verrou, le code gardé s'il y en a un.
    Autoriser { max: Palier },
}

/// Demande à Windows ce qu'il faut (la fenêtre administrateur), dans un fil à part : le jeu
/// continue de s'afficher pendant qu'elle est ouverte. La réponse arrive par le canal.
pub fn demander(d: Demande) -> std::sync::mpsc::Receiver<Result<(), String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let lance = std::thread::Builder::new()
        .name("controle parental".into())
        .spawn({
            let tx = tx.clone();
            move || {
                let _ = tx.send(executer(&d));
            }
        });
    if lance.is_err() {
        let _ = tx.send(Err("impossible de demander à Windows".into()));
    }
    rx
}

fn executer(d: &Demande) -> Result<(), String> {
    #[cfg(windows)]
    {
        let sid = win::sid_du_compte().ok_or("compte Windows introuvable")?;
        let params = match d {
            Demande::Poser { max, garde } => format!("{ARG} poser {sid} {} {garde}", max.nom()),
            Demande::Enlever => format!("{ARG} enlever {sid}"),
            Demande::Preuve => format!("{ARG} preuve"),
            Demande::Autoriser { max } => format!("{ARG} autoriser {sid} {}", max.nom()),
        };
        match win::lancer_eleve(&params)? {
            0 => Ok(()),
            2 => Err("Windows n'a pas donné les droits d'administrateur".into()),
            c => Err(format!("refusé par le jeu élevé (code {c})")),
        }
    }
    #[cfg(not(windows))]
    {
        fichier::appliquer(d)
    }
}

/// Le jeu relancé élevé par `demander` (`--controle-parental <action> …`) : fait l'action et
/// rend son code de sortie (0 : fait, 2 : pas élevé, 3 : demande invalide, 4 : registre
/// refusé). `None` : ce n'est pas ce lancement-là.
pub fn aide(args: &[String]) -> Option<i32> {
    if args.get(1).map(String::as_str) != Some(ARG) {
        return None;
    }
    Some(aide_action(&args[2..]))
}

fn aide_action(a: &[String]) -> i32 {
    let Some(d) = demande_lue(a) else {
        return 3;
    };
    #[cfg(windows)]
    {
        if !win::eleve() {
            return 2;
        }
        let r = match &d {
            (Demande::Poser { max, garde }, Some(sid)) => win::ecrire(
                &win::cle_compte(sid),
                &[("Code", garde.as_str()), ("Palier", max.nom())],
            ),
            (Demande::Enlever, Some(sid)) => win::effacer(&win::cle_compte(sid)),
            (Demande::Autoriser { max }, Some(sid)) => {
                win::ecrire(&win::cle_compte(sid), &[("Palier", max.nom())])
            }
            (Demande::Preuve, _) => Ok(()),
            _ => return 3,
        };
        if r.is_ok() {
            0
        } else {
            4
        }
    }
    #[cfg(not(windows))]
    {
        let _ = d;
        3
    }
}

/// Les arguments du jeu élevé, vérifiés : on n'écrit dans le registre que ce qui a la bonne
/// forme (un SID, un palier, un code haché).
fn demande_lue(a: &[String]) -> Option<(Demande, Option<String>)> {
    match a {
        [action, sid, max, garde] if action == "poser" && sid_valide(sid) && garde_valide(garde) => {
            let max = Palier::from_nom(max)?;
            Some((Demande::Poser { max, garde: garde.clone() }, Some(sid.clone())))
        }
        [action, sid] if action == "enlever" && sid_valide(sid) => {
            Some((Demande::Enlever, Some(sid.clone())))
        }
        [action, sid, max] if action == "autoriser" && sid_valide(sid) => {
            let max = Palier::from_nom(max)?;
            Some((Demande::Autoriser { max }, Some(sid.clone())))
        }
        [action] if action == "preuve" => Some((Demande::Preuve, None)),
        _ => None,
    }
}

fn sid_valide(sid: &str) -> bool {
    sid.len() < 200
        && sid.strip_prefix("S-1-").is_some_and(|r| {
            !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        })
}

// ---------------------------------------------------------------- Windows

/// (v472) Ce que rend `win::lancer_eleve` quand on répond « Non » dans la fenêtre de Windows
/// (le profil NVIDIA du jeu, `nvidia.rs`, ne redemande plus après ça).
#[cfg(windows)]
pub(crate) const REFUS_FENETRE: &str = "refusé dans la fenêtre de Windows";

// (v472) `pub(crate)` : le profil NVIDIA du jeu se demande aussi par `lancer_eleve`.
#[cfg(windows)]
pub(crate) mod win {
    use super::{Palier, Verrou, Verrous};
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_SUCCESS, HANDLE, HLOCAL, WIN32_ERROR,
    };
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TokenUser, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, HKEY,
        HKEY_LOCAL_MACHINE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_OPTION_NON_VOLATILE, REG_SZ,
        RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
    };

    /// La clé de la machine (tous les comptes : une école).
    pub const RACINE: &str = r"SOFTWARE\Policies\minelib";

    /// La clé du verrou d'un compte.
    pub fn cle_compte(sid: &str) -> String {
        format!(r"{RACINE}\Comptes\{sid}")
    }

    pub fn lire() -> Verrous {
        let verrou = |cle: &str| {
            let max = lire_valeur(cle, "Palier");
            let code = lire_valeur(cle, "Code").filter(|g| super::garde_valide(g));
            // Un code sans palier : le plus strict.
            (max.is_some() || code.is_some()).then(|| Verrou {
                max: max
                    .as_deref()
                    .and_then(Palier::from_nom)
                    .unwrap_or(Palier::ToutPublic),
                code,
            })
        };
        Verrous {
            compte: sid_du_compte().and_then(|sid| verrou(&cle_compte(&sid))),
            machine: verrou(RACINE),
            standard: !compte_admin(),
        }
    }

    /// (v382) Le compte Windows qui fait tourner le jeu est-il administrateur de ce PC (même
    /// sans être élevé : avec l'UAC, son jeton est « limité ») ? Sinon, un compte standard.
    /// Dans le doute, standard (le contenu le plus sûr).
    pub fn compte_admin() -> bool {
        use windows::Win32::Security::{
            CheckTokenMembership, CreateWellKnownSid, TokenElevationType,
            TokenElevationTypeFull, TokenElevationTypeLimited, WinBuiltinAdministratorsSid, PSID,
            TOKEN_ELEVATION_TYPE,
        };
        let kind = avec_jeton(|jeton| {
            let mut t = TOKEN_ELEVATION_TYPE::default();
            let mut taille = 0u32;
            // SAFETY : `t` a la taille donnée.
            unsafe {
                GetTokenInformation(
                    jeton,
                    TokenElevationType,
                    Some((&mut t as *mut TOKEN_ELEVATION_TYPE).cast()),
                    std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
                    &mut taille,
                )
            }
            .ok()?;
            Some(t)
        });
        if kind.is_some_and(|t| t == TokenElevationTypeLimited || t == TokenElevationTypeFull) {
            return true;
        }
        // Sans UAC (ou un compte standard) : membre du groupe Administrateurs ?
        let mut buf = [0u64; 12];
        let mut taille = std::mem::size_of_val(&buf) as u32;
        let sid = PSID(buf.as_mut_ptr().cast());
        // SAFETY : `buf` (96 octets) tient le plus grand SID connu (68).
        if unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut taille) }
            .is_err()
        {
            return false;
        }
        let mut membre = windows::core::BOOL(0);
        // SAFETY : SID valide dans `buf`, jeton de ce fil.
        unsafe { CheckTokenMembership(None, sid, &mut membre) }.is_ok() && membre.as_bool()
    }

    fn lire_valeur(cle: &str, nom: &str) -> Option<String> {
        let (cle, nom) = (HSTRING::from(cle), HSTRING::from(nom));
        let flags = RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY;
        let mut taille = 0u32;
        // SAFETY : chaînes vivantes, on ne demande d'abord que la taille.
        let r = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, &cle, &nom, flags, None, None, Some(&mut taille))
        };
        if r != ERROR_SUCCESS || taille == 0 || taille > 8192 {
            return None;
        }
        let mut buf = vec![0u16; (taille as usize).div_ceil(2)];
        // SAFETY : `buf` fait au moins `taille` octets.
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                &cle,
                &nom,
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut taille),
            )
        };
        if r != ERROR_SUCCESS {
            return None;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..n]))
    }

    fn ok(r: WIN32_ERROR) -> Result<(), String> {
        if r == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("registre : {r:?}"))
        }
    }

    pub fn ecrire(cle: &str, valeurs: &[(&str, &str)]) -> Result<(), String> {
        let mut h = HKEY::default();
        // SAFETY : chaîne vivante, `h` reçoit la clé ouverte.
        ok(unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                &HSTRING::from(cle),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_WOW64_64KEY,
                None,
                &mut h,
                None,
            )
        })?;
        let mut r = Ok(());
        for (nom, v) in valeurs {
            let w: Vec<u16> = v.encode_utf16().chain([0]).collect();
            // SAFETY : les octets de `w`, vivant pendant l'appel.
            let octets = unsafe { std::slice::from_raw_parts(w.as_ptr().cast::<u8>(), w.len() * 2) };
            // SAFETY : clé ouverte ci-dessus.
            r = ok(unsafe { RegSetValueExW(h, &HSTRING::from(*nom), None, REG_SZ, Some(octets)) });
            if r.is_err() {
                break;
            }
        }
        // SAFETY : clé ouverte ci-dessus, fermée une fois.
        unsafe {
            let _ = RegCloseKey(h);
        }
        r
    }

    pub fn effacer(cle: &str) -> Result<(), String> {
        // SAFETY : chaîne vivante ; le jeu est en 64 bits, la vue 64 bits du registre.
        let r = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &HSTRING::from(cle)) };
        // Déjà absente : c'est fait.
        if r == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        ok(r)
    }

    /// Le jeton de ce processus, fermé à la fin de `f`.
    fn avec_jeton<T>(f: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
        let mut jeton = HANDLE::default();
        // SAFETY : pseudo-poignée du processus, jeton fermé ci-dessous.
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut jeton) }.ok()?;
        let r = f(jeton);
        // SAFETY : ouvert ci-dessus.
        unsafe {
            let _ = CloseHandle(jeton);
        }
        r
    }

    /// Le SID du compte Windows qui fait tourner le jeu (« S-1-5-21-… »).
    pub fn sid_du_compte() -> Option<String> {
        avec_jeton(|jeton| {
            let mut taille = 0u32;
            // SAFETY : la taille seulement.
            let _ = unsafe { GetTokenInformation(jeton, TokenUser, None, 0, &mut taille) };
            if taille == 0 || taille > 4096 {
                return None;
            }
            // Aligné pour `TOKEN_USER`.
            let mut buf = vec![0u64; (taille as usize).div_ceil(8)];
            // SAFETY : `buf` fait au moins `taille` octets.
            unsafe {
                GetTokenInformation(jeton, TokenUser, Some(buf.as_mut_ptr().cast()), taille, &mut taille)
            }
            .ok()?;
            // SAFETY : rempli par Windows ci-dessus.
            let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
            let mut texte = PWSTR::null();
            // SAFETY : SID valide tant que `buf` vit ; texte libéré par `LocalFree`.
            unsafe { ConvertSidToStringSidW(user.User.Sid, &mut texte) }.ok()?;
            // SAFETY : chaîne rendue par Windows.
            let sid = unsafe { texte.to_string() }.ok();
            // SAFETY : allouée par `ConvertSidToStringSidW`.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(texte.0.cast())));
            }
            sid
        })
    }

    /// Ce processus a-t-il les droits d'administrateur (élevé) ?
    pub fn eleve() -> bool {
        avec_jeton(|jeton| {
            let mut e = TOKEN_ELEVATION::default();
            let mut taille = 0u32;
            // SAFETY : `e` a la taille donnée.
            unsafe {
                GetTokenInformation(
                    jeton,
                    TokenElevation,
                    Some((&mut e as *mut TOKEN_ELEVATION).cast()),
                    std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                    &mut taille,
                )
            }
            .ok()?;
            Some(e.TokenIsElevated != 0)
        })
        .unwrap_or(false)
    }

    /// Relance ce jeu élevé (la fenêtre administrateur de Windows) avec `params`, attend sa
    /// fin et rend son code de sortie.
    pub fn lancer_eleve(params: &str) -> Result<u32, String> {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
        use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
        use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let fichier = HSTRING::from(exe.to_string_lossy().as_ref());
        let verbe = HSTRING::from("runas");
        let params = HSTRING::from(params);
        // SAFETY : COM pour ce fil, comme le demande `ShellExecuteExW`.
        unsafe {
            let _ = CoInitializeEx(
                None,
                COINIT(COINIT_APARTMENTTHREADED.0 | COINIT_DISABLE_OLE1DDE.0),
            );
        }
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: PCWSTR(verbe.as_ptr()),
            lpFile: PCWSTR(fichier.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // SAFETY : chaînes vivantes jusqu'à la fin de l'appel.
        if let Err(e) = unsafe { ShellExecuteExW(&mut info) } {
            // ERROR_CANCELLED : « Non » dans la fenêtre de Windows.
            return Err(if e.code().0 as u32 == 0x8007_04C7 {
                super::REFUS_FENETRE.into()
            } else {
                format!("Windows : {e}")
            });
        }
        if info.hProcess.is_invalid() {
            return Err("le jeu élevé n'a pas démarré".into());
        }
        let mut code = 1u32;
        // SAFETY : processus rendu par `ShellExecuteExW` (`SEE_MASK_NOCLOSEPROCESS`).
        unsafe {
            let _ = WaitForSingleObject(info.hProcess, INFINITE);
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
            let _ = CloseHandle(info.hProcess);
        }
        Ok(code)
    }
}

// ---------------------------------------------------------------- hors de Windows

/// Hors de Windows (essais, développement) : le verrou dans `controle-parental.txt` du dossier
/// du jeu, sans protection.
#[cfg(not(windows))]
mod fichier {
    use super::{Demande, Palier, Verrou, Verrous};

    fn chemin() -> std::path::PathBuf {
        minelib_assets::data_dir().join("controle-parental.txt")
    }

    pub fn lire() -> Verrous {
        let Ok(texte) = std::fs::read_to_string(chemin()) else {
            return Verrous {
                standard: compte_standard_essai(),
                ..Verrous::default()
            };
        };
        let kv = minelib_assets::parse_kv(&texte);
        let code = kv.get("code").filter(|g| super::garde_valide(g)).cloned();
        let max = kv.get("palier").and_then(|p| Palier::from_nom(p));
        Verrous {
            compte: (max.is_some() || code.is_some()).then(|| Verrou {
                max: max.unwrap_or(Palier::ToutPublic),
                code,
            }),
            machine: None,
            standard: compte_standard_essai(),
        }
    }

    /// (v382) Hors de Windows, un compte « standard » pour les essais de l'interface
    /// (`MINELIB_COMPTE_STANDARD=1`).
    fn compte_standard_essai() -> bool {
        std::env::var("MINELIB_COMPTE_STANDARD").is_ok_and(|v| v == "1")
    }

    pub fn appliquer(d: &Demande) -> Result<(), String> {
        match d {
            Demande::Poser { max, garde } => {
                std::fs::write(chemin(), format!("code={garde}\npalier={}\n", max.nom()))
                    .map_err(|e| e.to_string())
            }
            // (Le dossier du jeu peut refuser d'effacer : un fichier vide ne verrouille rien.)
            Demande::Enlever => std::fs::write(chemin(), "").map_err(|e| e.to_string()),
            Demande::Preuve => Ok(()),
            Demande::Autoriser { max } => {
                let code = lire().compte.and_then(|v| v.code);
                let ligne = code.map(|c| format!("code={c}\n")).unwrap_or_default();
                std::fs::write(chemin(), format!("{ligne}palier={}\n", max.nom()))
                    .map_err(|e| e.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v495) La question du premier lancement : l'âge tapé choisit le palier.
    #[test]
    fn the_age_typed_at_the_first_launch_picks_the_content() {
        assert_eq!(Palier::pour_age(8), Palier::ToutPublic);
        assert_eq!(Palier::pour_age(11), Palier::ToutPublic);
        assert_eq!(Palier::pour_age(12), Palier::Douze);
        assert_eq!(Palier::pour_age(17), Palier::Douze);
        assert_eq!(Palier::pour_age(18), Palier::DixHuit);
        assert_eq!(Palier::pour_age(45), Palier::DixHuit);
        // Toujours borné par le contrôle parental de ce PC.
        let parent = Verrous {
            compte: Some(Verrou {
                code: Some("x".into()),
                max: Palier::Douze,
            }),
            ..Verrous::default()
        };
        assert_eq!(borne(Palier::pour_age(30), &parent), Palier::Douze);
    }

    #[test]
    fn pbkdf2_matches_the_reference() {
        // RFC 7914 (PBKDF2-HMAC-SHA256), et Python `hashlib.pbkdf2_hmac`.
        assert_eq!(
            hex(&pbkdf2(b"password", b"salt", 1)),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b"
        );
        assert_eq!(
            hex(&pbkdf2(b"password", b"salt", 2)),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43"
        );
        let sel = unhex("00112233445566778899aabbccddeeff").unwrap();
        assert_eq!(
            hex(&pbkdf2(b"1234", &sel, 1000)),
            "b8ad0f1dacec0beb4f418fadcb2ee5939ef45823391bb89692028dd1b67e9cef"
        );
    }

    #[test]
    fn a_code_opens_only_with_itself() {
        let sel = [7u8; 16];
        let garde = hacher_avec("246810", &sel, 1000);
        assert!(garde_valide(&garde), "{garde}");
        assert!(verifier("246810", &garde));
        assert!(!verifier("246811", &garde));
        assert!(!verifier("", &garde));
        // Abîmé : jamais accepté.
        assert!(!verifier("246810", &garde.replace("pbkdf2", "md5")));
        assert!(!verifier("246810", &garde[..garde.len() - 2]));
        assert!(!garde_valide("pbkdf2-sha256$10$00$00"));
        // Deux codes hachés du même code ne se ressemblent pas (sel au hasard).
        assert_ne!(hacher("1234"), hacher("1234"));
        assert!(code_valide("1234") && code_valide("12345678"));
        assert!(!code_valide("123") && !code_valide("123456789") && !code_valide("12a4"));
    }

    #[test]
    fn the_lock_caps_the_chosen_level() {
        assert!(Palier::ToutPublic < Palier::Douze && Palier::Douze < Palier::DixHuit);
        for p in Palier::TOUS {
            assert_eq!(Palier::from_nom(p.nom()), Some(p));
        }
        assert_eq!(Palier::default(), Palier::Douze);
        let aucun = Verrous::default();
        assert!(!aucun.actif());
        assert_eq!(borne(Palier::DixHuit, &aucun), Palier::DixHuit);
        let garde = hacher_avec("2468", &[1u8; 16], 1000);
        let parent = Verrous {
            compte: Some(Verrou {
                code: Some(garde),
                max: Palier::Douze,
            }),
            machine: None,
            standard: false,
        };
        assert_eq!(borne(Palier::DixHuit, &parent), Palier::Douze);
        assert_eq!(borne(Palier::ToutPublic, &parent), Palier::ToutPublic);
        assert!(parent.accepte("2468") && !parent.accepte("1357"));
        // L'école est plus stricte : elle l'emporte ; sans code, aucun code n'ouvre.
        let ecole = Verrous {
            machine: Some(Verrou {
                code: None,
                max: Palier::ToutPublic,
            }),
            ..parent.clone()
        };
        // (v382) Un compte standard : 12 ans au plus sans rien de permis (18 ans demande un
        // administrateur) ; ce qu'un administrateur a permis (sans code) borne sans verrouiller
        // la page.
        let standard = Verrous {
            standard: true,
            ..Verrous::default()
        };
        assert_eq!(standard.max(), Some(Palier::Douze));
        assert_eq!(borne(Palier::Douze, &standard), Palier::Douze);
        assert_eq!(borne(Palier::DixHuit, &standard), Palier::Douze);
        assert_eq!(borne(Palier::ToutPublic, &standard), Palier::ToutPublic);
        assert!(!standard.actif() && standard.borne_standard());
        let permis = Verrous {
            compte: Some(Verrou {
                code: None,
                max: Palier::DixHuit,
            }),
            standard: true,
            ..Verrous::default()
        };
        assert_eq!(borne(Palier::DixHuit, &permis), Palier::DixHuit);
        assert!(!permis.actif() && !permis.borne_standard());
        assert!(refus_avec("L'Évidé", Palier::DixHuit, Some(Palier::Douze), true)
            .contains("compte Windows standard"));
        assert_eq!(ecole.max(), Some(Palier::ToutPublic));
        assert!(ecole.accepte("2468"));
        let seule = Verrous {
            compte: None,
            ..ecole
        };
        assert!(!seule.accepte("2468"));
        assert_eq!(appliquer(Palier::DixHuit, &parent), Palier::Douze);
        // Ce qui ouvre quoi (pour ce fil d'essai).
        essai(Some(Palier::Douze));
        assert!(fps() && !gore() && !web_ouvert() && compte());
        essai(Some(Palier::ToutPublic));
        assert!(!fps() && !gore() && !compte());
        essai(None);
        assert!(fps() && gore() && web_ouvert());
        assert!(refus_avec("Le mode FPS", Palier::Douze, None, false).contains("12 ans et plus"));
        assert!(refus_avec("L'Évidé", Palier::DixHuit, Some(Palier::Douze), false)
            .contains("contrôle parental"));
        assert!(!refus_avec("L'Évidé", Palier::DixHuit, Some(Palier::DixHuit), false)
            .contains("contrôle parental"));
    }

    /// (v379) Le défaut passé à 12 ans : un ancien `palier=tout_public` (le défaut des v370 à
    /// v378) devient 12 ans une seule fois ; ensuite, tout public choisi reste tout public.
    #[test]
    fn the_old_default_becomes_twelve_once() {
        let dir = std::env::temp_dir().join(format!("minelib-contenu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = "tout_public".to_string();
        assert!(migrer_v379(&mut p, &dir));
        assert_eq!(p, "12");
        let mut p = "tout_public".to_string();
        assert!(!migrer_v379(&mut p, &dir));
        assert_eq!(p, "tout_public");
        let dir2 = dir.join("autre");
        std::fs::create_dir_all(&dir2).unwrap();
        let mut p = "18".to_string();
        assert!(!migrer_v379(&mut p, &dir2));
        assert_eq!(p, "18");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_raised_game_writes_only_well_formed_requests() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let garde = hacher_avec("2468", &[3u8; 16], 1000);
        let sid = "S-1-5-21-1004336348-1177238915-682003330-1001";
        assert_eq!(aide(&a(&["minelib.exe", "--navigateur-edge"])), None);
        assert!(matches!(
            demande_lue(&a(&["poser", sid, "12", &garde])),
            Some((Demande::Poser { max: Palier::Douze, .. }, Some(_)))
        ));
        assert!(demande_lue(&a(&["enlever", sid])).is_some());
        assert!(demande_lue(&a(&["preuve"])).is_some());
        assert!(matches!(
            demande_lue(&a(&["autoriser", sid, "18"])),
            Some((Demande::Autoriser { max: Palier::DixHuit }, Some(_)))
        ));
        assert!(demande_lue(&a(&["autoriser", sid, "21"])).is_none());
        assert!(demande_lue(&a(&["autoriser", "HKLM", "18"])).is_none());
        // Rien d'autre : ni une autre clé, ni un faux code, ni un palier inconnu.
        assert!(demande_lue(&a(&["poser", r"SOFTWARE\Microsoft", "12", &garde])).is_none());
        assert!(demande_lue(&a(&["poser", sid, "12", "1234"])).is_none());
        assert!(demande_lue(&a(&["poser", sid, "99", &garde])).is_none());
        assert!(demande_lue(&a(&["enlever", "S-1-"])).is_none());
        assert!(demande_lue(&a(&["effacer", sid])).is_none());
        assert!(!sid_valide("S-1-5-21-1..2;x"));
    }
}
