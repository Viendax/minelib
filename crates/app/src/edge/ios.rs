//! (v515) Le navigateur des écrans sur iPhone et iPad : « l'écran fonctionne pas » (Viendax,
//! 12 décembre, 23 h 03). Jusqu'ici, sur iPhone, les télés gardaient leur mire.
//!
//! Comme sur Android (`android.rs`), il n'y a pas d'autre programme : chaque écran est un
//! WKWebView (le WebKit de l'iPhone), dans le jeu même, avec le même protocole que le navigateur
//! de Windows, par deux tuyaux : `screen.rs` n'y voit aucune différence. Les vues sont posées
//! dans la fenêtre, sous celle du jeu (on ne les voit pas) ; leurs images sont prises par
//! WebKit (`takeSnapshotWithConfiguration`), aux images par seconde de l'onglet, et partent au
//! jeu, qui les pose sur la télé. Chaque page est mise en page à la taille de celle du PC
//! (1 280 pixels de large) : la vue fait 1 280 pixels de l'écran, son contenu réduit d'autant
//! (`pageZoom`), et le site de bureau est demandé (comme sur Android).
//!
//! Tout ce qui décide est ici, en Rust, comme ailleurs : le filtre des pages (`filtre.rs`, le
//! même fichier) sur chaque page et chaque cadre, le DNS familial de Cloudflare (`famille.rs`)
//! avant de les ouvrir, les pages du jeu servies sans réseau (le lecteur, le volet, la recherche
//! de Vimeo), les ordres des scripts reçus seulement de la page principale et des pages de
//! confiance (`proto::message_vers_jeu`). Ce que WebKit ne laisse pas faire : regarder chaque
//! ressource d'une page (images, scripts : seules les pages et les cadres passent par le
//! filtre), régler le volume d'une vidéo (seuls les boutons du téléphone le font : à 0, les
//! pages se taisent), donner de vrais évènements de souris et de clavier (le pont de la page
//! les fabrique, `ios_js.rs`).
//!
//! Le contenu tout public et 12 ans garde la mire, comme sur Android (`screen.rs`).
//!
//! Tout ce qui touche à WebKit se fait sur le fil principal (il l'exige) : les commandes du jeu,
//! lues sur un fil à part, y sont envoyées par GCD (`sur_le_fil_principal`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, CStr};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::{Block, RcBlock};
use objc2::encode::{Encode, Encoding};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{class, declare_class, msg_send, msg_send_id, mutability, ClassType, DeclaredClass};

use super::famille::{famille_refuse, sur};
use super::filtre::{self, Filtre, Refus};
use super::ios_js;
use super::proto::{self, Cmd, Outbox, Shared};
use super::scripts;

// WebKit (WKWebView) et CoreGraphics (les pixels des images) : liés au jeu.
#[link(name = "WebKit", kind = "framework")]
extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(espace: *mut c_void);
    fn CGBitmapContextCreate(
        donnees: *mut c_void,
        largeur: usize,
        hauteur: usize,
        bits: usize,
        pas: usize,
        espace: *mut c_void,
        info: u32,
    ) -> *mut c_void;
    fn CGContextSetInterpolationQuality(contexte: *mut c_void, qualite: i32);
    fn CGContextDrawImage(contexte: *mut c_void, rect: CGRect, image: *mut CGImage);
    fn CGContextRelease(contexte: *mut c_void);
}

/// Une image de CoreGraphics (`CGImageRef`).
#[repr(C)]
struct CGImage {
    _p: [u8; 0],
}

// SAFETY : `CGImageRef` est un pointeur sur la structure opaque `CGImage`.
unsafe impl objc2::encode::RefEncode for CGImage {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
}

/// `kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little` : BGRA en mémoire, ce que
/// le jeu attend.
const BGRA: u32 = 2 | (2 << 12);
/// `kCGInterpolationMedium`.
const INTERPOLATION_MOYENNE: i32 = 4;

/// Un objet GCD (la file du fil principal).
#[repr(C)]
struct FileGcd {
    _p: [u8; 0],
}

extern "C" {
    static _dispatch_main_q: FileGcd;
    fn dispatch_async_f(
        file: *const FileGcd,
        contexte: *mut c_void,
        travail: extern "C" fn(*mut c_void),
    );
    fn dispatch_after_f(
        quand: u64,
        file: *const FileGcd,
        contexte: *mut c_void,
        travail: extern "C" fn(*mut c_void),
    );
    fn dispatch_time(depuis: u64, delta_ns: i64) -> u64;
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

// SAFETY : les mêmes champs, dans le même ordre, que les structures de CoreGraphics (CGFloat :
// un double sur les iPhone 64 bits), sous leurs noms.
unsafe impl Encode for CGPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
// SAFETY : voir plus haut.
unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
// SAFETY : voir plus haut.
unsafe impl Encode for CGRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CGPoint::ENCODING, CGSize::ENCODING]);
}

/// L'agent de Safari sur Mac : les pages comme sur PC (le site de bureau), pas celles d'un
/// téléphone.
const AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

/// Un verdict du DNS familial vaut une heure.
const VERDICT_S: u64 = 3600;

/// Le navigateur en marche : ce que les fils lisent.
struct Hote {
    out: Shared,
    filtre: Filtre,
    /// Le site complet de YouTube (solo), jamais le lecteur du jeu.
    site: bool,
    etat: Mutex<Etat>,
}

#[derive(Default)]
struct Etat {
    /// Une pub joue dans le lecteur de l'onglet.
    pubs: HashMap<u32, bool>,
    /// DNS familial : verdicts (refusé ?), par hôte.
    verdicts: HashMap<String, (bool, Instant)>,
    /// Hôtes dont le DNS familial n'a pas répondu, déjà dits au journal.
    avertis: HashSet<String>,
}

/// Le navigateur en marche (un à la fois : le jeu en relance un quand le précédent s'arrête).
static HOTE: Mutex<Option<Arc<Hote>>> = Mutex::new(None);

fn hote() -> Option<Arc<Hote>> {
    HOTE.lock().ok()?.clone()
}

/// La boucle des images tourne (une seule à la fois).
static TIC: AtomicBool = AtomicBool::new(false);
/// Le numéro de la prochaine décision de navigation en attente (DNS familial).
static DEMANDE: AtomicU64 = AtomicU64::new(1);

/// Un onglet : la vue de WebKit et ce que le jeu en sait. (Sur le fil principal seulement.)
struct Onglet {
    /// La vue (retenue : rendue par `fermer_vue`).
    vue: *mut AnyObject,
    delegue: Retained<Delegue>,
    /// L'image de l'onglet, en pixels ; la largeur de mise en page de la page (le volet à
    /// côté).
    w: i32,
    h: i32,
    largeur: i32,
    /// Pixels de l'écran par point.
    echelle: f64,
    /// Une image est demandée à WebKit (pas une autre avant elle).
    photo: bool,
    derniere: Option<Instant>,
    /// La page du jeu servie à cette adresse (sa navigation passe sans redemander).
    servie: Option<String>,
    /// Déjà dit au journal : la taille de la première page, la première image, un échec.
    dit_page: bool,
    dit_image: bool,
    dit_echec: bool,
}

/// Une décision de navigation en attente du DNS familial : l'onglet, et la réponse à WebKit.
type Attente = (u32, RcBlock<dyn Fn(isize)>);

/// Ce que le fil principal sait du navigateur.
struct Navigateur {
    opts: proto::Options,
    /// Taille demandée pour un onglet (`cote`), avant son ouverture.
    cotes: HashMap<u32, (i32, i32)>,
    /// Le volume des écrans (0 à 1).
    volume: f32,
    onglets: HashMap<u32, Onglet>,
    /// Les décisions de navigation en attente du DNS familial (leur réponse à WebKit).
    attentes: HashMap<u64, Attente>,
    /// Le navigateur auquel ces onglets appartiennent.
    hote: Arc<Hote>,
    /// Ce que l'histoire de chaque onglet permettait, dit au jeu (`MLBH`) : relu deux fois par
    /// seconde (une page qui change d'adresse sans se recharger, comme YouTube, ne le dit pas).
    historiques: HashMap<u32, u32>,
}

thread_local! {
    /// Sur le fil principal seulement.
    static NAV: RefCell<Option<Navigateur>> = const { RefCell::new(None) };
}

/// Fait `f` sur le fil principal (par la file principale de GCD), plus tard.
fn sur_le_fil_principal(f: impl FnOnce() + Send + 'static) {
    type Travail = Box<dyn FnOnce() + Send>;
    extern "C" fn lance(contexte: *mut c_void) {
        // SAFETY : le pointeur vient de `Box::into_raw` ci-dessous, rendu une seule fois.
        let f = unsafe { Box::from_raw(contexte as *mut Travail) };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
            log::warn!("écrans (iPhone) : une commande a échoué (panique)");
        }
    }
    let f: Box<Travail> = Box::new(Box::new(f));
    // SAFETY : `_dispatch_main_q` est la file principale de GCD (`dispatch_get_main_queue`) ;
    // le travail est une fonction `extern "C"` qui reprend son contexte une fois.
    unsafe {
        dispatch_async_f(
            std::ptr::addr_of!(_dispatch_main_q),
            Box::into_raw(f) as *mut c_void,
            lance,
        );
    }
}

/// Fait `f` sur le fil principal dans `apres`.
fn plus_tard(apres: Duration, f: fn()) {
    extern "C" fn lance(contexte: *mut c_void) {
        // SAFETY : `contexte` est la fonction passée ci-dessous.
        let f: fn() = unsafe { std::mem::transmute::<*mut c_void, fn()>(contexte) };
        if std::panic::catch_unwind(f).is_err() {
            log::warn!("écrans (iPhone) : la boucle des images a échoué (panique)");
            TIC.store(false, Ordering::Relaxed);
        }
    }
    // SAFETY : voir `sur_le_fil_principal` ; DISPATCH_TIME_NOW vaut 0.
    unsafe {
        let quand = dispatch_time(0, apres.as_nanos().min(i64::MAX as u128) as i64);
        dispatch_after_f(
            quand,
            std::ptr::addr_of!(_dispatch_main_q),
            f as *mut c_void,
            lance,
        );
    }
}

/// Une chaîne d'Objective-C (gardée par le bassin de libération de la boucle de UIKit).
fn ns(s: &str) -> *mut AnyObject {
    let c = std::ffi::CString::new(s.replace('\0', "")).unwrap_or_default();
    // SAFETY : `stringWithUTF8String:` copie la chaîne C, valable pendant l'appel.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

/// Le texte d'une NSString (vide si nulle).
fn texte(s: *mut AnyObject) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY : `s` est une NSString ; `UTF8String` est valable tant qu'elle l'est (le temps de la
    // copie).
    unsafe {
        let p: *const std::ffi::c_char = msg_send![s, UTF8String];
        if p.is_null() {
            return String::new();
        }
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// L'adresse d'une NSURLRequest (vide si nulle).
fn adresse_de(requete: *mut AnyObject) -> String {
    if requete.is_null() {
        return String::new();
    }
    // SAFETY : `requete` est une NSURLRequest ; son URL peut être nulle.
    unsafe {
        let url: *mut AnyObject = msg_send![requete, URL];
        if url.is_null() {
            return String::new();
        }
        texte(msg_send![url, absoluteString])
    }
}

/// Lance le navigateur des écrans : `args` comme ceux du programme sous Windows
/// (`proto::Options`), `ordres` le tuyau des commandes du jeu, `sortie` celui de ses images et
/// évènements. Rend la main tout de suite (un fil lit les commandes, un autre écrit au jeu).
/// Appelé par le jeu sur le fil principal.
pub fn lancer(
    args: Vec<String>,
    ordres: std::io::PipeReader,
    sortie: std::io::PipeWriter,
) -> Result<(), String> {
    let opts = proto::Options::parse(args.into_iter());
    let (mut filtre, mot) = Filtre::charge(opts.filtre, opts.listes.as_deref());
    if opts.sans_compte {
        filtre = filtre.sans_compte();
    }
    log::info!(
        "écrans (iPhone) : filtrage des pages et des cadres : {mot} ; connexion à un compte : {} ; \
         DNS familial de Cloudflare vérifié par le jeu",
        if opts.sans_compte { "non" } else { "oui" }
    );
    let out: Shared = Arc::new((Mutex::new(Outbox::default()), std::sync::Condvar::new()));
    let h = Arc::new(Hote {
        out: out.clone(),
        filtre,
        site: opts.site,
        etat: Mutex::new(Etat::default()),
    });
    *HOTE.lock().map_err(|e| e.to_string())? = Some(h.clone());
    // Les onglets d'un navigateur d'avant (tombé) se ferment ; celui-ci repart de rien.
    let volume = opts.volume as f32 / 100.0;
    let (opts2, h2) = (opts.clone(), h.clone());
    sur_le_fil_principal(move || {
        let nav = Navigateur {
            opts: opts2,
            cotes: HashMap::new(),
            volume,
            onglets: HashMap::new(),
            attentes: HashMap::new(),
            hote: h2,
            historiques: HashMap::new(),
        };
        let avant = NAV.with(|n| n.borrow_mut().replace(nav));
        if let Some(mut avant) = avant {
            let ids: Vec<u32> = avant.onglets.keys().copied().collect();
            for id in ids {
                if let Some(o) = avant.onglets.remove(&id) {
                    fermer_vue(o);
                }
            }
        }
    });
    {
        let out = out.clone();
        std::thread::Builder::new()
            .name("ecrans-sortie".into())
            .spawn(move || proto::send_out_to(out, sortie))
            .map_err(|e| e.to_string())?;
    }
    std::thread::Builder::new()
        .name("ecrans-ordres".into())
        .spawn(move || boucle(h, ordres))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Lit les commandes du jeu jusqu'à `quit` (ou la fin du tuyau : le jeu a fermé le navigateur),
/// et les fait faire sur le fil principal, dans l'ordre.
fn boucle(h: Arc<Hote>, ordres: std::io::PipeReader) {
    for ligne in BufReader::new(ordres).lines() {
        let Ok(ligne) = ligne else { break };
        let Some(cmd) = proto::parse_cmd(&ligne) else {
            continue;
        };
        if cmd == Cmd::Quit {
            break;
        }
        let h = h.clone();
        sur_le_fil_principal(move || commande(&h, cmd));
    }
    let h2 = h.clone();
    sur_le_fil_principal(move || {
        // Seulement si c'est encore ce navigateur-là (le jeu a pu en relancer un).
        let fini = NAV.with(|n| {
            let mut n = n.borrow_mut();
            if n.as_ref().is_some_and(|x| Arc::ptr_eq(&x.hote, &h2)) {
                n.take()
            } else {
                None
            }
        });
        if let Some(mut nav) = fini {
            let ids: Vec<u32> = nav.onglets.keys().copied().collect();
            for id in ids {
                if let Some(o) = nav.onglets.remove(&id) {
                    fermer_vue(o);
                }
            }
            for (_, (_, r)) in nav.attentes.drain() {
                r.call((0,));
            }
        }
    });
    if let Ok(mut g) = HOTE.lock() {
        if g.as_ref().is_some_and(|x| Arc::ptr_eq(x, &h)) {
            *g = None;
        }
    }
    fermer_sortie(&h.out);
    log::info!("écrans (iPhone) : navigateur arrêté");
}

/// Plus rien ne part au jeu : son lecteur voit la fin du tuyau.
fn fermer_sortie(out: &Shared) {
    let (lock, cv) = &**out;
    if let Ok(mut o) = lock.lock() {
        o.closed = true;
    }
    cv.notify_one();
}

/// Ce que fait une commande sur une vue : un script, une page, l'histoire.
enum Geste {
    Script(String),
    Arriere,
    Avant,
}

/// Une commande du jeu, sur le fil principal.
fn commande(h: &Arc<Hote>, cmd: Cmd) {
    let geste = |id: u32, g: Geste| (id, g);
    let a_faire: Option<(u32, Geste)> = match cmd {
        Cmd::Quit | Cmd::Recapture(_) | Cmd::Focus(_) => None,
        Cmd::Open(id, url) => {
            ouvrir(h, id, url);
            None
        }
        Cmd::Close(id) => {
            let o = avec_nav(|n| {
                n.historiques.remove(&id);
                n.onglets.remove(&id)
            })
            .flatten();
            if let Some(o) = o {
                fermer_vue(o);
            }
            if let Ok(mut e) = h.etat.lock() {
                e.pubs.remove(&id);
            }
            None
        }
        Cmd::Cote(id, w, hh) => {
            avec_nav(|n| n.cotes.insert(id, (w.clamp(64, 3840), hh.clamp(64, 2160))));
            None
        }
        Cmd::Move(id, x, y) => Some(geste(id, Geste::Script(ios_js::souris(0, x, y)))),
        Cmd::Down(id, x, y) => Some(geste(id, Geste::Script(ios_js::souris(1, x, y)))),
        Cmd::Up(id, x, y) => Some(geste(id, Geste::Script(ios_js::souris(2, x, y)))),
        Cmd::Wheel(id, x, y, dy) => Some(geste(id, Geste::Script(ios_js::molette(x, y, dy)))),
        Cmd::Text(id, t) => Some(geste(id, Geste::Script(ios_js::texte(&t)))),
        Cmd::Key(id, nom) => ios_js::touche(&nom).map(|js| geste(id, Geste::Script(js))),
        Cmd::Blur(id) => Some(geste(id, Geste::Script(scripts::BLUR_JS.to_string()))),
        Cmd::Double(id) => Some(geste(id, Geste::Script(ios_js::DOUBLE_JS.to_string()))),
        Cmd::Eval(id, js) => Some(geste(id, Geste::Script(js))),
        Cmd::Back(id) => Some(geste(id, Geste::Arriere)),
        Cmd::Forward(id) => Some(geste(id, Geste::Avant)),
        Cmd::Largeur(id, l) => {
            largeur(id, l);
            None
        }
        Cmd::Fps(id, fps) => {
            if let Ok(mut o) = h.out.0.lock() {
                o.fps.insert(id, fps.clamp(1, proto::MAX_FPS));
            }
            None
        }
        // Le volume de tous les écrans : les lecteurs des pages (YouTube : son réglage ; une
        // vidéo seule ne se règle pas sur iPhone, elle se tait à 0).
        Cmd::Volume(p) => {
            let v = p.clamp(0, 100) as f32 / 100.0;
            let vues = avec_nav(|n| {
                n.volume = v;
                n.onglets.values().map(|o| o.vue).collect::<Vec<_>>()
            })
            .unwrap_or_default();
            let js = format!("{};{}", crate::screen::volume_js(v), ios_js::muet(v));
            for vue in vues {
                evaluer(vue, &js);
            }
            None
        }
    };
    let Some((id, g)) = a_faire else { return };
    let Some(vue) = avec_nav(|n| n.onglets.get(&id).map(|o| o.vue)).flatten() else {
        return;
    };
    match g {
        Geste::Script(js) => evaluer(vue, &js),
        // SAFETY : sur le fil principal ; `vue` est une WKWebView vivante (dans les onglets).
        Geste::Arriere => unsafe {
            let peut: Bool = msg_send![vue, canGoBack];
            if peut.as_bool() {
                let _: *mut AnyObject = msg_send![vue, goBack];
            }
        },
        // SAFETY : voir plus haut.
        Geste::Avant => unsafe {
            let peut: Bool = msg_send![vue, canGoForward];
            if peut.as_bool() {
                let _: *mut AnyObject = msg_send![vue, goForward];
            }
        },
    }
}

/// `f` sur l'état du navigateur (fil principal), s'il y en a un. Jamais d'appel à WebKit
/// dedans : il peut rappeler le jeu.
fn avec_nav<R>(f: impl FnOnce(&mut Navigateur) -> R) -> Option<R> {
    NAV.with(|n| n.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Un script dans la page principale de la vue.
fn evaluer(vue: *mut AnyObject, js: &str) {
    // SAFETY : sur le fil principal ; `vue` est une WKWebView vivante ; pas de suite à
    // l'évaluation (bloc nul).
    unsafe {
        let rien: Option<&Block<dyn Fn(*mut AnyObject, *mut AnyObject)>> = None;
        let _: () = msg_send![vue, evaluateJavaScript: ns(js), completionHandler: rien];
    }
}

/// Ce que dit le filtre d'une navigation.
#[derive(Debug, PartialEq)]
enum Decision {
    Oui,
    /// Ouvrir plutôt cette adresse (le lecteur du jeu, SafeSearch).
    Ailleurs(String),
    Non,
}

/// Une page (principale ou d'un cadre) va s'ouvrir dans l'onglet `id` : le filtre, comme sous
/// Windows et sur Android. Une page principale refusée est dite au jeu.
fn naviguer(h: &Hote, id: u32, url: &str, principale: bool) -> Decision {
    if url.starts_with("about:") || url.starts_with("blob:") || url.starts_with("data:") {
        return Decision::Oui;
    }
    if let Err(refus) = h.filtre.juge(url) {
        log::info!(
            "écrans (iPhone) : onglet {id} : {} refusée ({}) : {url}",
            if principale { "page" } else { "cadre" },
            refus.raison()
        );
        if principale {
            proto::push_event(&h.out, *b"MLBX", id, refus as u32, Vec::new());
        }
        return Decision::Non;
    }
    if !principale {
        return Decision::Oui;
    }
    // (v210) Une vidéo du site : le lecteur du jeu ; (v246) en ligne seulement.
    let neuf = if h.site {
        None
    } else {
        filtre::vers_lecteur(url)
    }
    .or_else(|| {
        filtre::recherche_google(url)
            .then(|| filtre::avec_safe(url))
            .flatten()
    });
    match neuf.filter(|n| n != url) {
        Some(neuf) => Decision::Ailleurs(neuf),
        None => Decision::Oui,
    }
}

/// La page du jeu servie à cette adresse (sans réseau), s'il y en a une.
fn page_du_jeu(url: &str) -> Option<&'static str> {
    if filtre::est_lecteur(url) {
        Some(scripts::LECTEUR_HTML)
    } else if scripts::est(url, scripts::RECHERCHE_VIMEO) {
        Some(scripts::RECHERCHE_VIMEO_HTML)
    } else if scripts::est(url, scripts::VOLET) {
        Some(scripts::VOLET_HTML)
    } else {
        None
    }
}

/// Le DNS familial a-t-il déjà répondu pour cet hôte (vrai : refusé) ? `None` : à demander.
fn verdict_connu(h: &Hote, hote: &str) -> Option<bool> {
    if sur(hote) {
        return Some(false);
    }
    let mut e = h.etat.lock().ok()?;
    e.verdicts
        .retain(|_, (_, t)| t.elapsed() < Duration::from_secs(VERDICT_S));
    e.verdicts.get(hote).map(|(refuse, _)| *refuse)
}

/// Retient la réponse du DNS familial (rien : pas de réponse, on laisse passer).
fn retenir_verdict(h: &Hote, hote: &str, v: Option<bool>) -> bool {
    if let Ok(mut e) = h.etat.lock() {
        match v {
            Some(refuse) => {
                e.verdicts
                    .insert(hote.to_string(), (refuse, Instant::now()));
            }
            None => {
                if e.avertis.insert(hote.to_string()) {
                    log::info!(
                        "écrans (iPhone) : DNS familial : pas de réponse pour {hote} (laissé passer)"
                    );
                }
            }
        }
    }
    v.unwrap_or(false)
}

/// Ouvre `url` dans l'onglet `id` (créé s'il n'existe pas), si le filtre le permet.
fn ouvrir(h: &Arc<Hote>, id: u32, url: String) {
    let url = match naviguer(h, id, &url, true) {
        Decision::Oui => url,
        Decision::Ailleurs(neuf) => neuf,
        Decision::Non => return,
    };
    let existante = avec_nav(|n| n.onglets.get(&id).map(|o| o.vue)).flatten();
    if let Some(vue) = existante {
        charger(id, vue, &url);
        return;
    }
    let Some((w, hh, js)) = avec_nav(|n| {
        let (w, hh) = n
            .cotes
            .get(&id)
            .copied()
            .unwrap_or((n.opts.width, n.opts.height));
        (w, hh, scripts_de(n, id))
    }) else {
        return;
    };
    if let Ok(mut o) = h.out.0.lock() {
        let fps = avec_nav(|n| n.opts.fps).unwrap_or(30);
        o.fps.entry(id).or_insert(fps);
    }
    let Some(o) = creer_vue(id, w, hh, &js) else {
        log::warn!("écrans (iPhone) : onglet {id} : la vue de WebKit n'a pas pu être créée");
        crate::screen::souci_navigateur("la vue de WebKit n'a pas pu être créée");
        return;
    };
    let vue = o.vue;
    avec_nav(|n| n.onglets.insert(id, o));
    log::info!("écrans (iPhone) : onglet {id} ouvert ({w} × {hh})");
    charger(id, vue, &url);
    tic_demarre();
}

/// Charge `url` dans la vue : une page du jeu est servie sans réseau.
fn charger(id: u32, vue: *mut AnyObject, url: &str) {
    // SAFETY : sur le fil principal ; `vue` est une WKWebView vivante ; les objets créés ici
    // sont rendus au bassin de libération (classes d'usine) ou tenus par WebKit.
    unsafe {
        let nsurl: *mut AnyObject = msg_send![class!(NSURL), URLWithString: ns(url)];
        if nsurl.is_null() {
            log::info!("écrans (iPhone) : onglet {id} : adresse illisible : {url}");
            return;
        }
        if let Some(html) = page_du_jeu(url) {
            avec_nav(|n| {
                if let Some(o) = n.onglets.get_mut(&id) {
                    o.servie = Some(url.to_string());
                }
            });
            let _: *mut AnyObject = msg_send![vue, loadHTMLString: ns(html), baseURL: nsurl];
        } else {
            let requete: *mut AnyObject = msg_send![class!(NSURLRequest), requestWithURL: nsurl];
            let _: *mut AnyObject = msg_send![vue, loadRequest: requete];
        }
    }
}

/// Les scripts posés dans chaque page de l'onglet `id` : ceux d'Edge (`win.rs`), et le volume
/// des écrans (une fois le lecteur de la page prêt) ; comme sur Android.
fn scripts_de(n: &Navigateur, id: u32) -> String {
    let mut js = String::new();
    if n.opts.site {
        js.push_str("window.__mlb_site=1;");
    }
    if n.cotes.contains_key(&id) {
        js.push_str("window.__mlb_cote=1;");
    }
    for s in [scripts::PAGE_JS, scripts::SUIVI_JS, scripts::FIN_SHORT_JS] {
        js.push_str(s);
        js.push(';');
    }
    if n.opts.scroll {
        js.push_str(scripts::SCROLL_JS);
        js.push(';');
    }
    js.push_str(&format!(
        "if(!window.__mlb_vol_pose){{window.__mlb_vol_pose=1;setTimeout(()=>{{{};{}}},1500);}}",
        crate::screen::volume_js(n.volume),
        ios_js::muet(n.volume)
    ));
    js
}

/// La largeur de mise en page de l'onglet (pixels) : plus étroite que l'onglet, la page se met
/// en page dans sa partie gauche (le volet est à côté), comme sur PC.
fn largeur(id: u32, l: i32) {
    let Some((vue, l, hh, echelle)) = avec_nav(|n| {
        let o = n.onglets.get_mut(&id)?;
        let l = if l <= 0 || l >= o.w { o.w } else { l.max(200) };
        o.largeur = l;
        Some((o.vue, l, o.h, o.echelle))
    })
    .flatten() else {
        return;
    };
    // SAFETY : sur le fil principal ; `vue` est une WKWebView vivante.
    unsafe {
        let cadre = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: l as f64 / echelle,
                height: hh as f64 / echelle,
            },
        };
        let _: () = msg_send![vue, setFrame: cadre];
    }
}

declare_class!(
    /// Le délégué d'une vue : la politique de navigation, ce que disent ses scripts, son
    /// histoire, la chute de son moteur, les permissions (toutes refusées).
    struct Delegue;

    // SAFETY : NSObject n'a pas d'exigence pour ses sous-classes ; pas de `Drop`.
    unsafe impl ClassType for Delegue {
        type Super = NSObject;
        type Mutability = mutability::InteriorMutable;
        const NAME: &'static str = "MinelibEcransDelegue";
    }

    impl DeclaredClass for Delegue {
        type Ivars = u32;
    }

    // SAFETY : les signatures sont celles de WKNavigationDelegate et WKScriptMessageHandler
    // (objets, bloc `void (^)(WKNavigationActionPolicy)` avec un NSInteger).
    unsafe impl Delegue {
        #[method(webView:decidePolicyForNavigationAction:decisionHandler:)]
        fn decide(&self, vue: *mut AnyObject, action: *mut AnyObject, reponse: &Block<dyn Fn(isize)>) {
            let id = *self.ivars();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                politique(id, vue, action, reponse)
            }));
            if r.is_err() {
                reponse.call((0,));
            }
        }

        #[method(webView:didCommitNavigation:)]
        fn engagee(&self, vue: *mut AnyObject, _navigation: *mut AnyObject) {
            let id = *self.ivars();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| historique(id, vue)));
        }

        #[method(webView:didFinishNavigation:)]
        fn finie(&self, vue: *mut AnyObject, _navigation: *mut AnyObject) {
            let id = *self.ivars();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                historique(id, vue);
                diagnostic(id, vue);
            }));
        }

        // (v529) Une page qui ne s'ouvre pas (réseau, certificat, adresse) : au journal, et dit
        // sous le réticule (`screen::souci_navigateur`). Avant, rien ne le disait.
        #[method(webView:didFailProvisionalNavigation:withError:)]
        fn ratee_avant(&self, _vue: *mut AnyObject, _navigation: *mut AnyObject, erreur: *mut AnyObject) {
            let id = *self.ivars();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                page_ratee(id, erreur)
            }));
        }

        #[method(webView:didFailNavigation:withError:)]
        fn ratee(&self, _vue: *mut AnyObject, _navigation: *mut AnyObject, erreur: *mut AnyObject) {
            let id = *self.ivars();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                page_ratee(id, erreur)
            }));
        }

        #[method(webViewWebContentProcessDidTerminate:)]
        fn tombee(&self, _vue: *mut AnyObject) {
            let id = *self.ivars();
            let _ = std::panic::catch_unwind(|| moteur_tombe(id));
        }

        // Ni caméra, ni micro, ni mouvements du téléphone pour une page (comme sur Android).
        #[method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:)]
        fn capture(
            &self,
            _vue: *mut AnyObject,
            _origine: *mut AnyObject,
            _cadre: *mut AnyObject,
            _genre: isize,
            reponse: &Block<dyn Fn(isize)>,
        ) {
            // WKPermissionDecisionDeny.
            reponse.call((2,));
        }

        #[method(webView:requestDeviceOrientationAndMotionPermissionForOrigin:initiatedByFrame:decisionHandler:)]
        fn mouvements(
            &self,
            _vue: *mut AnyObject,
            _origine: *mut AnyObject,
            _cadre: *mut AnyObject,
            reponse: &Block<dyn Fn(isize)>,
        ) {
            reponse.call((2,));
        }

        #[method(userContentController:didReceiveScriptMessage:)]
        fn message(&self, _controleur: *mut AnyObject, message: *mut AnyObject) {
            let id = *self.ivars();
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                message_de_la_page(id, message)
            }));
        }
    }
);

impl Delegue {
    fn nouveau(id: u32) -> Retained<Self> {
        let this = Self::alloc().set_ivars(id);
        // SAFETY : `init` de NSObject, sur un objet tout juste alloué.
        unsafe { msg_send_id![super(this), init] }
    }
}

/// La politique de navigation (fil principal) : le filtre, les pages du jeu, le DNS familial.
fn politique(id: u32, vue: *mut AnyObject, action: *mut AnyObject, reponse: &Block<dyn Fn(isize)>) {
    const ANNULER: isize = 0;
    const PERMETTRE: isize = 1;
    let Some(h) = hote() else {
        reponse.call((ANNULER,));
        return;
    };
    // SAFETY : sur le fil principal ; objets donnés par WebKit pour cet appel.
    let (url, principale, nouvelle_fenetre) = unsafe {
        let requete: *mut AnyObject = msg_send![action, request];
        let cadre: *mut AnyObject = msg_send![action, targetFrame];
        let principale = cadre.is_null() || {
            let p: Bool = msg_send![cadre, isMainFrame];
            p.as_bool()
        };
        (adresse_de(requete), principale, cadre.is_null())
    };
    // La page du jeu qu'on vient de servir (`loadHTMLString`) : sa navigation passe. (Son adresse
    // est celle de la page, peut-être écrite autrement par WebKit : la même page du jeu suffit.)
    if principale {
        let servie = avec_nav(|n| {
            let o = n.onglets.get_mut(&id)?;
            let pareille = o.servie.as_deref().is_some_and(|s| {
                s == url || (page_du_jeu(&url).is_some() && page_du_jeu(s) == page_du_jeu(&url))
            });
            pareille.then(|| o.servie.take())
        })
        .flatten()
        .is_some();
        if servie || url.starts_with("about:") {
            reponse.call((PERMETTRE,));
            return;
        }
    }
    match naviguer(&h, id, &url, principale) {
        Decision::Non => {
            reponse.call((ANNULER,));
            return;
        }
        Decision::Ailleurs(neuf) => {
            reponse.call((ANNULER,));
            sur_le_fil_principal(move || recharger(id, neuf));
            return;
        }
        Decision::Oui => {}
    }
    // Une page du jeu : servie sans réseau, à sa place.
    if principale && page_du_jeu(&url).is_some() {
        reponse.call((ANNULER,));
        sur_le_fil_principal(move || recharger(id, url));
        return;
    }
    // Un lien qui ouvrirait une autre fenêtre : dans la même vue.
    if nouvelle_fenetre {
        reponse.call((ANNULER,));
        sur_le_fil_principal(move || recharger(id, url));
        return;
    }
    let Some(nom) = filtre::hote(&url) else {
        reponse.call((PERMETTRE,));
        return;
    };
    match verdict_connu(&h, &nom) {
        Some(refuse) => {
            if refuse {
                refus_famille(&h, id, &url, principale);
            }
            reponse.call((if refuse { ANNULER } else { PERMETTRE },));
        }
        None => {
            // Demandé au DNS familial sur un autre fil ; la réponse à WebKit attend (4 s au plus).
            let n = DEMANDE.fetch_add(1, Ordering::Relaxed);
            let gardee = reponse.copy();
            if avec_nav(|nav| nav.attentes.insert(n, (id, gardee))).is_none() {
                reponse.call((ANNULER,));
                return;
            }
            let h2 = h.clone();
            let lance = std::thread::Builder::new()
                .name("ecrans-famille".into())
                .spawn(move || {
                    let refuse = retenir_verdict(&h2, &nom, famille_refuse(&nom));
                    sur_le_fil_principal(move || {
                        if refuse {
                            refus_famille(&h2, id, &url, principale);
                        }
                        if let Some((_, r)) = avec_nav(|nav| nav.attentes.remove(&n)).flatten() {
                            r.call((if refuse { ANNULER } else { PERMETTRE },));
                        }
                    });
                });
            if lance.is_err() {
                if let Some((_, r)) = avec_nav(|nav| nav.attentes.remove(&n)).flatten() {
                    r.call((PERMETTRE,));
                }
            }
        }
    }
    let _ = vue;
}

/// Une page refusée par le DNS familial : dite au jeu si c'est la page principale.
fn refus_famille(h: &Hote, id: u32, url: &str, principale: bool) {
    log::info!(
        "écrans (iPhone) : onglet {id} : {} refusée (DNS familial) : {url}",
        if principale { "page" } else { "cadre" }
    );
    if principale {
        proto::push_event(&h.out, *b"MLBX", id, Refus::Famille as u32, Vec::new());
    }
}

/// Ouvre `url` dans l'onglet `id` existant (après une navigation refusée pour aller ailleurs).
fn recharger(id: u32, url: String) {
    if let Some(vue) = avec_nav(|n| n.onglets.get(&id).map(|o| o.vue)).flatten() {
        charger(id, vue, &url);
    }
}

/// Une fois par onglet, au journal : la taille de la page vue par ses scripts (pour vérifier la
/// mise en page de 1 280 pixels) et l'échelle de l'écran.
fn diagnostic(id: u32, vue: *mut AnyObject) {
    let deja = avec_nav(|n| {
        n.onglets
            .get_mut(&id)
            .map(|o| std::mem::replace(&mut o.dit_page, true))
    })
    .flatten()
    .unwrap_or(true);
    if deja {
        return;
    }
    let fin = RcBlock::new(move |resultat: *mut AnyObject, _erreur: *mut AnyObject| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY : sur le fil principal ; le résultat est une NSString (ou nul).
            let t = unsafe {
                if resultat.is_null() {
                    String::new()
                } else {
                    texte(msg_send![resultat, description])
                }
            };
            log::info!("écrans (iPhone) : onglet {id} : la page se voit en {t} (largeur, hauteur, pixels par point, hôte)");
        }));
    });
    // SAFETY : sur le fil principal ; `vue` est une WKWebView vivante ; le bloc est copié par
    // WebKit.
    unsafe {
        let js = ns("JSON.stringify([innerWidth,innerHeight,devicePixelRatio,location.host])");
        let _: () = msg_send![vue, evaluateJavaScript: js, completionHandler: &*fin];
    }
}

/// L'histoire de la vue (pages précédente et suivante), dite au jeu.
fn historique(id: u32, vue: *mut AnyObject) {
    let Some(h) = hote() else { return };
    // SAFETY : sur le fil principal ; `vue` est la WKWebView de ce délégué.
    let (arriere, avant) = unsafe {
        let a: Bool = msg_send![vue, canGoBack];
        let b: Bool = msg_send![vue, canGoForward];
        (a.as_bool(), b.as_bool())
    };
    let bits = u32::from(arriere) | (u32::from(avant) << 1);
    // Seulement ce qui a changé (relu deux fois par seconde).
    let neuf = avec_nav(|n| n.historiques.insert(id, bits) != Some(bits)).unwrap_or(true);
    if neuf {
        proto::push_event(&h.out, *b"MLBH", id, bits, Vec::new());
    }
}

/// (v529) Une page ne s'ouvre pas : son erreur au journal, et sous le réticule. Une navigation
/// annulée (le filtre, une nouvelle page demandée avant la fin : `NSURLErrorCancelled`, -999)
/// n'en est pas une.
fn page_ratee(id: u32, erreur: *mut AnyObject) {
    if erreur.is_null() {
        return;
    }
    // SAFETY : sur le fil principal ; `erreur` est une NSError vivante.
    let (code, pourquoi) = unsafe {
        let code: isize = msg_send![erreur, code];
        (code, texte(msg_send![erreur, localizedDescription]))
    };
    if code == -999 {
        return;
    }
    log::warn!("écrans (iPhone) : onglet {id} : la page ne s'ouvre pas ({code}) : {pourquoi}");
    crate::screen::souci_navigateur(format!("la page ne s'ouvre pas ({pourquoi})"));
}

/// Le moteur des pages de WebKit est tombé : le jeu voit le navigateur s'arrêter et le relance,
/// comme sous Windows et sur Android.
fn moteur_tombe(id: u32) {
    log::warn!(
        "écrans (iPhone) : onglet {id} : le moteur des pages est tombé, arrêt (le jeu relance)"
    );
    crate::screen::souci_navigateur("le moteur des pages de WebKit est tombé");
    if let Some(h) = hote() {
        fermer_sortie(&h.out);
    }
}

/// Ce que disent les scripts de la page principale (pas ceux d'un cadre).
fn message_de_la_page(id: u32, message: *mut AnyObject) {
    let Some(h) = hote() else { return };
    // SAFETY : sur le fil principal ; `message` est le WKScriptMessage de cet appel.
    let (corps, principale, source) = unsafe {
        let corps: *mut AnyObject = msg_send![message, body];
        let est_texte: Bool = if corps.is_null() {
            Bool::NO
        } else {
            msg_send![corps, isKindOfClass: class!(NSString)]
        };
        let corps = if est_texte.as_bool() {
            texte(corps)
        } else {
            String::new()
        };
        let cadre: *mut AnyObject = msg_send![message, frameInfo];
        if cadre.is_null() {
            return;
        }
        let p: Bool = msg_send![cadre, isMainFrame];
        let requete: *mut AnyObject = msg_send![cadre, request];
        (corps, p.as_bool(), adresse_de(requete))
    };
    if !principale || corps.is_empty() {
        return;
    }
    if let Ok(mut e) = h.etat.lock() {
        proto::message_vers_jeu(id, &corps, &source, &h.out, &mut e.pubs, &|d| {
            log::info!("écrans (iPhone) : onglet {id} : lecteur : {d}")
        });
    };
}

/// La fenêtre de l'appli (celle du jeu).
fn fenetre() -> *mut AnyObject {
    // SAFETY : sur le fil principal ; UIApplication existe dès le lancement.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        if app.is_null() {
            return std::ptr::null_mut();
        }
        let f: *mut AnyObject = msg_send![app, keyWindow];
        if !f.is_null() {
            return f;
        }
        let toutes: *mut AnyObject = msg_send![app, windows];
        if toutes.is_null() {
            return std::ptr::null_mut();
        }
        msg_send![toutes, firstObject]
    }
}

/// La vue d'un nouvel onglet, de `w` × `h` pixels, posée dans la fenêtre sous celle du jeu.
fn creer_vue(id: u32, w: i32, h: i32, scripts: &str) -> Option<Onglet> {
    let fen = fenetre();
    if fen.is_null() {
        return None;
    }
    let delegue = Delegue::nouveau(id);
    // SAFETY : sur le fil principal ; chaque objet créé par `new`/`alloc` est rendu (`release`)
    // ou gardé par l'onglet (la vue, rendue par `fermer_vue`) ; les objets d'usine sont au bassin
    // de libération. `setPageZoom:` (iOS 14) est vérifié avant l'appel.
    unsafe {
        let ecran: *mut AnyObject = msg_send![class!(UIScreen), mainScreen];
        let echelle: f64 = if ecran.is_null() {
            2.0
        } else {
            msg_send![ecran, scale]
        };
        let echelle = if echelle.is_finite() && echelle >= 1.0 {
            echelle
        } else {
            2.0
        };
        let config: *mut AnyObject = msg_send![class!(WKWebViewConfiguration), new];
        if config.is_null() {
            return None;
        }
        // Les vidéos dans la page (sur iPhone, sinon, le lecteur d'Apple en plein écran) ; elles
        // démarrent sans geste ; ni image dans l'image, ni AirPlay.
        let _: () = msg_send![config, setAllowsInlineMediaPlayback: Bool::YES];
        let _: () = msg_send![config, setMediaTypesRequiringUserActionForPlayback: 0usize];
        let _: () = msg_send![config, setAllowsPictureInPictureMediaPlayback: Bool::NO];
        let _: () = msg_send![config, setAllowsAirPlayForMediaPlayback: Bool::NO];
        // Le site de bureau (WKContentModeDesktop).
        let pages: *mut AnyObject = msg_send![config, defaultWebpagePreferences];
        if !pages.is_null() {
            let _: () = msg_send![pages, setPreferredContentMode: 2isize];
        }
        let controleur: *mut AnyObject = msg_send![config, userContentController];
        let _: () =
            msg_send![controleur, addScriptMessageHandler: &*delegue, name: ns(ios_js::CANAL)];
        ajouter_scripts(controleur, scripts);
        let cadre = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: w as f64 / echelle,
                height: h as f64 / echelle,
            },
        };
        let vue: *mut AnyObject = msg_send![class!(WKWebView), alloc];
        let vue: *mut AnyObject = msg_send![vue, initWithFrame: cadre, configuration: config];
        let _: () = msg_send![config, release];
        if vue.is_null() {
            return None;
        }
        let _: () = msg_send![vue, setNavigationDelegate: &*delegue];
        let _: () = msg_send![vue, setUIDelegate: &*delegue];
        let _: () = msg_send![vue, setCustomUserAgent: ns(AGENT)];
        let zoom = objc2::sel!(setPageZoom:);
        let peut: Bool = msg_send![vue, respondsToSelector: zoom];
        if peut.as_bool() {
            let _: () = msg_send![vue, setPageZoom: 1.0 / echelle];
        }
        let _: () = msg_send![vue, setUserInteractionEnabled: Bool::NO];
        let defile: *mut AnyObject = msg_send![vue, scrollView];
        if !defile.is_null() {
            let _: () = msg_send![defile, setShowsVerticalScrollIndicator: Bool::NO];
            let _: () = msg_send![defile, setShowsHorizontalScrollIndicator: Bool::NO];
        }
        // Sous la vue du jeu (au fond de la fenêtre) : WebKit la dessine, on ne la voit pas.
        let _: () = msg_send![fen, insertSubview: vue, atIndex: 0isize];
        Some(Onglet {
            vue,
            delegue,
            w,
            h,
            largeur: w,
            echelle,
            photo: false,
            derniere: None,
            servie: None,
            dit_page: false,
            dit_image: false,
            dit_echec: false,
        })
    }
}

/// Les scripts de chaque page principale : le pont de l'iPhone au début, ceux du jeu à la fin
/// du chargement (ils ne se posent qu'une fois par page).
///
/// # Safety
/// Sur le fil principal ; `controleur` est un WKUserContentController vivant.
unsafe fn ajouter_scripts(controleur: *mut AnyObject, scripts: &str) {
    for (source, quand) in [(ios_js::PONT_JS, 0isize), (scripts, 1isize)] {
        let s: *mut AnyObject = msg_send![class!(WKUserScript), alloc];
        let s: *mut AnyObject = msg_send![
            s,
            initWithSource: ns(source),
            injectionTime: quand,
            forMainFrameOnly: Bool::YES
        ];
        if !s.is_null() {
            let _: () = msg_send![controleur, addUserScript: s];
            let _: () = msg_send![s, release];
        }
    }
}

/// Ferme la vue d'un onglet : plus de messages, plus de délégué, retirée de la fenêtre, rendue.
fn fermer_vue(o: Onglet) {
    // SAFETY : sur le fil principal ; `o.vue` a été retenue à sa création, rendue ici une fois
    // (l'onglet est consommé).
    unsafe {
        let _: () = msg_send![o.vue, stopLoading];
        let config: *mut AnyObject = msg_send![o.vue, configuration];
        if !config.is_null() {
            let controleur: *mut AnyObject = msg_send![config, userContentController];
            if !controleur.is_null() {
                let _: () =
                    msg_send![controleur, removeScriptMessageHandlerForName: ns(ios_js::CANAL)];
                let _: () = msg_send![controleur, removeAllUserScripts];
            }
        }
        let rien: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![o.vue, setNavigationDelegate: rien];
        let _: () = msg_send![o.vue, setUIDelegate: rien];
        let _: () = msg_send![o.vue, removeFromSuperview];
        let _: () = msg_send![o.vue, release];
    }
    drop(o.delegue);
}

/// La boucle des images démarre (si elle ne tourne pas déjà).
fn tic_demarre() {
    if !TIC.swap(true, Ordering::Relaxed) {
        plus_tard(Duration::from_millis(16), tic);
    }
}

/// Toutes les 16 ms, sur le fil principal : une image est demandée à WebKit pour chaque onglet
/// qui en veut une (ses images par seconde) et n'en attend pas déjà une.
fn tic() {
    let Some(h) = hote() else {
        TIC.store(false, Ordering::Relaxed);
        return;
    };
    // L'histoire des onglets, deux fois par seconde (voir `Navigateur::historiques`).
    static TOURS: AtomicU64 = AtomicU64::new(0);
    if TOURS.fetch_add(1, Ordering::Relaxed).is_multiple_of(30) {
        let vues: Vec<(u32, *mut AnyObject)> =
            avec_nav(|n| n.onglets.iter().map(|(i, o)| (*i, o.vue)).collect()).unwrap_or_default();
        for (id, vue) in vues {
            historique(id, vue);
        }
    }
    let a_prendre = avec_nav(|n| {
        let mut v = Vec::new();
        for (id, o) in n.onglets.iter_mut() {
            if o.photo || !proto::frame_due(&h.out, *id, o.derniere) {
                continue;
            }
            o.photo = true;
            o.derniere = Some(Instant::now());
            v.push((*id, o.vue, o.w, o.h, o.largeur, o.echelle));
        }
        (v, !n.onglets.is_empty())
    });
    let Some((a_prendre, encore)) = a_prendre else {
        TIC.store(false, Ordering::Relaxed);
        return;
    };
    for (id, vue, w, hh, l, echelle) in a_prendre {
        photo(id, vue, w, hh, l, echelle);
    }
    if encore {
        plus_tard(Duration::from_millis(16), tic);
    } else {
        TIC.store(false, Ordering::Relaxed);
    }
}

/// Demande à WebKit l'image de la vue (la page dans sa largeur `l`), puis l'envoie au jeu en
/// `w` × `h` pixels BGRA.
fn photo(id: u32, vue: *mut AnyObject, w: i32, h: i32, l: i32, echelle: f64) {
    let demande = Instant::now();
    let fin = RcBlock::new(move |image: *mut AnyObject, erreur: *mut AnyObject| {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let px = pixels(image, w, h, l);
            let reussie = px.is_some();
            if let (Some(hote), Some(px)) = (hote(), px) {
                proto::push_frame(&hote.out, id, w as u32, h as u32, px);
            }
            // Au journal : la première image de l'onglet, et le premier échec.
            let dire = avec_nav(|n| {
                let o = n.onglets.get_mut(&id)?;
                o.photo = false;
                let drapeau = if reussie {
                    &mut o.dit_image
                } else {
                    &mut o.dit_echec
                };
                Some(!std::mem::replace(drapeau, true))
            })
            .flatten()
            .unwrap_or(false);
            if dire && reussie {
                log::info!(
                    "écrans (iPhone) : onglet {id} : première image ({w} × {h}, en {} ms)",
                    demande.elapsed().as_millis()
                );
            } else if dire {
                // SAFETY : sur le fil principal ; `erreur` est une NSError (ou nul).
                let pourquoi = unsafe {
                    if erreur.is_null() {
                        String::from("pas d'image")
                    } else {
                        texte(msg_send![erreur, localizedDescription])
                    }
                };
                log::warn!(
                    "écrans (iPhone) : onglet {id} : image de la page impossible : {pourquoi}"
                );
                crate::screen::souci_navigateur(format!(
                    "WebKit ne donne pas d'image de la page ({pourquoi})"
                ));
            }
        }));
    });
    // SAFETY : sur le fil principal ; `vue` est une WKWebView vivante ; la configuration est
    // rendue après l'appel (WebKit la copie) ; le bloc est copié par WebKit.
    unsafe {
        let config: *mut AnyObject = msg_send![class!(WKSnapshotConfiguration), new];
        if config.is_null() {
            return;
        }
        let largeur: *mut AnyObject =
            msg_send![class!(NSNumber), numberWithDouble: l as f64 / echelle];
        let _: () = msg_send![config, setSnapshotWidth: largeur];
        let _: () = msg_send![config, setAfterScreenUpdates: Bool::NO];
        let _: () = msg_send![vue, takeSnapshotWithConfiguration: config, completionHandler: &*fin];
        let _: () = msg_send![config, release];
    }
}

/// Les pixels BGRA (`w` × `h`) d'une image de page (UIImage) : la page dans sa partie gauche
/// (`l` pixels), le reste blanc.
fn pixels(image: *mut AnyObject, w: i32, h: i32, l: i32) -> Option<Vec<u8>> {
    if image.is_null() || w <= 0 || h <= 0 {
        return None;
    }
    let (w, h, l) = (w as usize, h as usize, l.clamp(1, w) as usize);
    let mut px = vec![255u8; w * h * 4];
    // SAFETY : `image` est une UIImage ; son CGImage vit autant qu'elle (pendant cet appel) ; le
    // contexte dessine dans `px`, de `w` × `h` × 4 octets, puis est rendu.
    unsafe {
        let cg: *mut CGImage = msg_send![image, CGImage];
        if cg.is_null() {
            return None;
        }
        let espace = CGColorSpaceCreateDeviceRGB();
        let contexte =
            CGBitmapContextCreate(px.as_mut_ptr() as *mut c_void, w, h, 8, w * 4, espace, BGRA);
        CGColorSpaceRelease(espace);
        if contexte.is_null() {
            return None;
        }
        CGContextSetInterpolationQuality(contexte, INTERPOLATION_MOYENNE);
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: l as f64,
                height: h as f64,
            },
        };
        CGContextDrawImage(contexte, rect, cg);
        CGContextRelease(contexte);
    }
    Some(px)
}
