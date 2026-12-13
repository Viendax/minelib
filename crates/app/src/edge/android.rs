//! (v502) Le navigateur des écrans sur Android : « Je ne vois pas les sites internet sur l'écran,
//! tout doit fonctionner comme sur PC » (Viendax, 12 décembre).
//!
//! Sous Windows, le navigateur est un programme à part (Edge, `win.rs`) : le jeu lui écrit des
//! commandes et lit ses images et ses évènements (`proto`). Ici, il n'y a pas d'autre programme :
//! chaque écran est un WebView d'Android (le Chromium du système), dans `Ecrans.java`, qui dessine
//! sur un écran virtuel dont les images arrivent au jeu. Ce module fait le navigateur pour le
//! reste du jeu, avec le même protocole, par deux tuyaux au lieu de l'entrée et de la sortie d'un
//! programme : `screen.rs` n'y voit aucune différence.
//!
//! Tout ce qui décide est ici, en Rust, comme sous Windows : le filtre des pages (`filtre.rs`,
//! le même fichier), le DNS familial de Cloudflare (`famille.rs`), le lecteur du jeu servi sans
//! réseau, les ordres des scripts reçus seulement des pages de confiance
//! (`proto::message_vers_jeu`). La partie Java ne fait qu'obéir (`Jeu.ecrans`) et demander
//! (`Jeu.ecrans…`, les méthodes natives enregistrées ici). Une question à laquelle Rust ne répond
//! pas (erreur) vaut un refus.
//!
//! Le contenu tout public et 12 ans n'ouvre pas encore de pages ici : le mode restreint de YouTube
//! se règle sous Windows par les noms des serveurs de Google (`Restreint::hote_dns`), ce que le
//! WebView d'Android ne permet pas. Ces joueurs gardent la mire, comme avant (`screen.rs`).

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use jni::errors::LogErrorAndDefault;
use jni::objects::{JByteBuffer, JClass, JString, JValue};
use jni::sys::{jboolean, jint};
use jni::{jni_sig, jni_str, EnvUnowned, NativeMethod};

use super::android_outils::{bgra, image_valable, touche};
use super::famille::{famille_refuse, sur};
use super::filtre::{self, Filtre, Refus};
use super::proto::{self, Cmd, Outbox, Shared};
use super::scripts;

/// Ce que le jeu demande à `Ecrans.java` (les mêmes numéros que ses constantes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
enum Ordre {
    Ouvrir = 1,
    Charger = 2,
    Fermer = 3,
    Souris = 4,
    Molette = 5,
    Touche = 6,
    Script = 7,
    Focus = 8,
    Scripts = 9,
    Largeur = 10,
    Arriere = 11,
    Avant = 12,
    Texte = 13,
    Quitter = 14,
    Double = 16,
}

/// Les réponses aux questions de la partie Java (une lettre, puis le reste) : `a` la page ou la
/// ressource se charge, `x` refusée, `o<adresse>` ouvrir plutôt cette adresse, `h<html>` cette
/// page, servie par le jeu.
const OUI: &str = "a";
const NON: &str = "x";

/// Un verdict du DNS familial vaut une heure.
const VERDICT_S: u64 = 3600;

/// Le navigateur en marche : ce que les questions de la partie Java (sur ses fils) lisent.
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
    /// Dernière adresse de page principale demandée, par onglet.
    principales: HashMap<u32, String>,
    /// DNS familial : verdicts (refusé ?), par hôte.
    verdicts: HashMap<String, (bool, Instant)>,
    /// Hôtes dont le DNS familial n'a pas répondu, déjà dits au journal.
    avertis: HashSet<String>,
    /// Le dernier envoi d'une image, par onglet (pas plus de ses images par seconde).
    derniere: HashMap<u32, Instant>,
}

/// Le navigateur en marche (un à la fois : le jeu en relance un quand le précédent s'arrête).
static HOTE: Mutex<Option<Arc<Hote>>> = Mutex::new(None);

/// Les méthodes natives de `Jeu` sont enregistrées (une fois par lancement du jeu).
static NATIVES: OnceLock<Result<(), String>> = OnceLock::new();

fn hote() -> Option<Arc<Hote>> {
    HOTE.lock().ok()?.clone()
}

/// Lance le navigateur des écrans : `args` comme ceux du programme sous Windows
/// (`proto::Options`), `ordres` le tuyau des commandes du jeu, `sortie` celui de ses images et
/// évènements. Rend la main tout de suite (un fil lit les commandes, un autre écrit au jeu).
pub fn lancer(
    args: Vec<String>,
    ordres: std::io::PipeReader,
    sortie: std::io::PipeWriter,
) -> Result<(), String> {
    NATIVES.get_or_init(enregistrer).clone()?;
    let opts = proto::Options::parse(args.into_iter());
    let (mut filtre, mot) = Filtre::charge(opts.filtre, opts.listes.as_deref());
    if opts.sans_compte {
        filtre = filtre.sans_compte();
    }
    log::info!(
        "écrans (Android) : filtrage des pages : {mot} ; connexion à un compte : {} ; DNS familial \
         de Cloudflare vérifié par le jeu",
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
    {
        let out = out.clone();
        std::thread::Builder::new()
            .name("ecrans-sortie".into())
            .spawn(move || proto::send_out_to(out, sortie))
            .map_err(|e| e.to_string())?;
    }
    std::thread::Builder::new()
        .name("ecrans-ordres".into())
        .spawn(move || boucle(h, opts, ordres))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Lit les commandes du jeu jusqu'à `quit` (ou la fin du tuyau : le jeu a fermé le navigateur).
fn boucle(h: Arc<Hote>, opts: proto::Options, ordres: std::io::PipeReader) {
    let mut n = Navigateur {
        h: h.clone(),
        opts,
        ouverts: HashSet::new(),
        cotes: HashMap::new(),
        volume: 1.0,
    };
    n.volume = n.opts.volume as f32 / 100.0;
    for ligne in BufReader::new(ordres).lines() {
        let Ok(ligne) = ligne else { break };
        let Some(cmd) = proto::parse_cmd(&ligne) else {
            continue;
        };
        if cmd == Cmd::Quit {
            break;
        }
        n.commande(cmd);
    }
    java(Ordre::Quitter, 0, [0; 3], "");
    if let Ok(mut g) = HOTE.lock() {
        if g.as_ref().is_some_and(|x| Arc::ptr_eq(x, &h)) {
            *g = None;
        }
    }
    fermer_sortie(&h.out);
    log::info!("écrans (Android) : navigateur arrêté");
}

/// Plus rien ne part au jeu : son lecteur voit la fin du tuyau.
fn fermer_sortie(out: &Shared) {
    let (lock, cv) = &**out;
    if let Ok(mut o) = lock.lock() {
        o.closed = true;
    }
    cv.notify_one();
}

/// Ce que le fil des commandes sait des onglets.
struct Navigateur {
    h: Arc<Hote>,
    opts: proto::Options,
    ouverts: HashSet<u32>,
    /// Taille demandée pour un onglet (`cote`), avant son ouverture.
    cotes: HashMap<u32, (i32, i32)>,
    /// Le volume des écrans (0 à 1).
    volume: f32,
}

impl Navigateur {
    fn commande(&mut self, cmd: Cmd) {
        let ouvert = |id: &u32| self.ouverts.contains(id);
        match cmd {
            Cmd::Quit => {}
            Cmd::Open(id, url) => self.ouvrir(id, url),
            Cmd::Close(id) => {
                if self.ouverts.remove(&id) {
                    java(Ordre::Fermer, id, [0; 3], "");
                }
                if let Ok(mut e) = self.h.etat.lock() {
                    e.pubs.remove(&id);
                    e.principales.remove(&id);
                    e.derniere.remove(&id);
                }
            }
            Cmd::Cote(id, w, h) => {
                self.cotes
                    .insert(id, (w.clamp(64, 3840), h.clamp(64, 2160)));
            }
            Cmd::Move(id, x, y) if ouvert(&id) => java(Ordre::Souris, id, [x, y, 0], ""),
            Cmd::Down(id, x, y) if ouvert(&id) => java(Ordre::Souris, id, [x, y, 1], ""),
            Cmd::Up(id, x, y) if ouvert(&id) => java(Ordre::Souris, id, [x, y, 2], ""),
            Cmd::Wheel(id, x, y, dy) if ouvert(&id) => java(Ordre::Molette, id, [x, y, dy], ""),
            Cmd::Text(id, texte) if ouvert(&id) => java(Ordre::Texte, id, [0; 3], &texte),
            Cmd::Key(id, nom) if ouvert(&id) => {
                if let Some((code, meta)) = touche(&nom) {
                    java(Ordre::Touche, id, [code, meta, 0], "");
                }
            }
            Cmd::Blur(id) if ouvert(&id) => java(Ordre::Script, id, [0; 3], scripts::BLUR_JS),
            Cmd::Focus(id) if ouvert(&id) => java(Ordre::Focus, id, [0; 3], ""),
            Cmd::Double(id) if ouvert(&id) => java(Ordre::Double, id, [0; 3], scripts::LECTEUR_JS),
            Cmd::Eval(id, js) if ouvert(&id) => java(Ordre::Script, id, [0; 3], &js),
            Cmd::Largeur(id, l) if ouvert(&id) => java(Ordre::Largeur, id, [l, 0, 0], ""),
            Cmd::Back(id) if ouvert(&id) => java(Ordre::Arriere, id, [0; 3], ""),
            Cmd::Forward(id) if ouvert(&id) => java(Ordre::Avant, id, [0; 3], ""),
            Cmd::Fps(id, fps) => {
                if let Ok(mut o) = self.h.out.0.lock() {
                    o.fps.insert(id, fps.clamp(1, proto::MAX_FPS));
                }
            }
            // Le volume de tous les écrans : sous Windows, celui des sons d'Edge ; ici, celui des
            // lecteurs des pages (le jeu et les pages jouent dans le même processus).
            Cmd::Volume(p) => {
                self.volume = p.clamp(0, 100) as f32 / 100.0;
                let ids: Vec<u32> = self.ouverts.iter().copied().collect();
                for id in ids {
                    java(Ordre::Scripts, id, [0; 3], &self.scripts(id));
                    java(
                        Ordre::Script,
                        id,
                        [0; 3],
                        &crate::screen::volume_js(self.volume),
                    );
                }
            }
            // (Rien à recapturer : l'écran virtuel donne toujours ses images.)
            Cmd::Recapture(_) => {}
            // Une commande pour un onglet fermé.
            _ => {}
        }
    }

    /// Ouvre `url` dans l'onglet `id` (créé s'il n'existe pas), si le filtre le permet.
    fn ouvrir(&mut self, id: u32, url: String) {
        let url = match naviguer(&self.h, id, &url, true, false) {
            Decision::Oui => url,
            Decision::Ailleurs(neuf) => neuf,
            Decision::Non => return,
        };
        if let Ok(mut e) = self.h.etat.lock() {
            e.principales.insert(id, url.clone());
        }
        if self.ouverts.contains(&id) {
            java(Ordre::Charger, id, [0; 3], &url);
            return;
        }
        let (w, h) = self
            .cotes
            .get(&id)
            .copied()
            .unwrap_or((self.opts.width, self.opts.height));
        if let Ok(mut o) = self.h.out.0.lock() {
            o.fps.insert(id, self.opts.fps);
        }
        java(Ordre::Scripts, id, [0; 3], &self.scripts(id));
        java(Ordre::Ouvrir, id, [w, h, 0], &url);
        self.ouverts.insert(id);
    }

    /// Les scripts posés dans chaque page de l'onglet `id` : ceux d'Edge (`win.rs`), et le
    /// volume des écrans (une fois le lecteur de la page prêt).
    fn scripts(&self, id: u32) -> String {
        let mut js = String::new();
        if self.opts.site {
            js.push_str("window.__mlb_site=1;");
        }
        if self.cotes.contains_key(&id) {
            js.push_str("window.__mlb_cote=1;");
        }
        for s in [scripts::PAGE_JS, scripts::SUIVI_JS, scripts::FIN_SHORT_JS] {
            js.push_str(s);
            js.push(';');
        }
        if self.opts.scroll {
            js.push_str(scripts::SCROLL_JS);
            js.push(';');
        }
        js.push_str(&format!(
            "if(!window.__mlb_vol_pose){{window.__mlb_vol_pose=1;setTimeout(()=>{{{}}},1500);}}",
            crate::screen::volume_js(self.volume)
        ));
        js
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
/// Windows (`win.rs`, `NavigationStarting`). Une page principale refusée est dite au jeu.
fn naviguer(h: &Hote, id: u32, url: &str, principale: bool, redirige: bool) -> Decision {
    if let Err(refus) = h.filtre.juge(url) {
        log::info!(
            "écrans (Android) : onglet {id} : {} refusée ({}) : {url}",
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
    // (v210) Une vidéo du site : le lecteur du jeu ; (v246) en ligne seulement ; (v284) pas
    // après une redirection du site.
    let neuf = if h.site || redirige {
        None
    } else {
        filtre::vers_lecteur(url)
    }
    .or_else(|| {
        filtre::recherche_google(url)
            .then(|| filtre::avec_safe(url))
            .flatten()
    });
    if let Some(neuf) = neuf.filter(|n| n != url) {
        return Decision::Ailleurs(neuf);
    }
    if let Ok(mut e) = h.etat.lock() {
        e.principales.insert(id, url.to_string());
    }
    Decision::Oui
}

/// Une ressource que la page charge : les pages du jeu servies sans réseau, le filtre, le DNS
/// familial (comme `win.rs`, `ressource`). `None` : refusée.
fn ressource(h: &Hote, id: u32, url: &str, principale: bool) -> Result<Option<&'static str>, ()> {
    // Les images et les vidéos que la page fabrique elle-même (une vidéo de YouTube se lit par
    // une adresse `blob:`) : rien ne vient du réseau. (Edge ne les montre pas à `ressource`.)
    if url.starts_with("blob:") || url.starts_with("data:") {
        return Ok(None);
    }
    // (v210) La page du lecteur ; (v284) la recherche de Vimeo ; (v289) le volet des écrans.
    if filtre::est_lecteur(url) {
        return Ok(Some(scripts::LECTEUR_HTML));
    }
    if scripts::est(url, scripts::RECHERCHE_VIMEO) {
        return Ok(Some(scripts::RECHERCHE_VIMEO_HTML));
    }
    if scripts::est(url, scripts::VOLET) {
        return Ok(Some(scripts::VOLET_HTML));
    }
    // (Un retour en arrière ne demande rien à `naviguer` : le filtre est redit ici.)
    if let Err(refus) = h.filtre.juge(url) {
        if principale {
            log::info!(
                "écrans (Android) : onglet {id} : page refusée ({}) : {url}",
                refus.raison()
            );
            proto::push_event(&h.out, *b"MLBX", id, refus as u32, Vec::new());
        }
        return Err(());
    }
    let Some(hote) = filtre::hote(url) else {
        return Ok(None);
    };
    if sur(&hote) {
        return Ok(None);
    }
    if refuse_par_famille(h, &hote) {
        if principale
            || h.etat
                .lock()
                .is_ok_and(|e| e.principales.get(&id).is_some_and(|u| u == url))
        {
            log::info!("écrans (Android) : onglet {id} : page refusée (DNS familial) : {url}");
            proto::push_event(&h.out, *b"MLBX", id, Refus::Famille as u32, Vec::new());
        }
        return Err(());
    }
    Ok(None)
}

/// Le DNS familial refuse-t-il `hote` ? Demandé une fois par heure et par hôte (sur le fil du
/// WebView qui pose la question, jusqu'à 4 secondes) ; sans réponse, on laisse passer, comme
/// sous Windows.
fn refuse_par_famille(h: &Hote, hote: &str) -> bool {
    if let Ok(mut e) = h.etat.lock() {
        e.verdicts
            .retain(|_, (_, t)| t.elapsed() < Duration::from_secs(VERDICT_S));
        if let Some((refuse, _)) = e.verdicts.get(hote) {
            return *refuse;
        }
    }
    let v = famille_refuse(hote);
    if let Ok(mut e) = h.etat.lock() {
        match v {
            Some(refuse) => {
                e.verdicts
                    .insert(hote.to_string(), (refuse, Instant::now()));
            }
            None => {
                if e.avertis.insert(hote.to_string()) {
                    log::info!("écrans (Android) : DNS familial : pas de réponse pour {hote} (laissé passer)");
                }
            }
        }
    }
    v.unwrap_or(false)
}

/// Un ordre à `Ecrans.java` (par `Jeu.ecrans`, fait sur le fil de l'interface d'Android).
fn java(quoi: Ordre, id: u32, n: [i32; 3], texte: &str) {
    let r = crate::mobile::java_activite(|env, activite| {
        let t = env.new_string(texte)?;
        let r = env.call_method(
            &activite,
            jni_str!("ecrans"),
            jni_sig!("(IIIIILjava/lang/String;)V"),
            &[
                JValue::Int(quoi as i32),
                JValue::Int(id as i32),
                JValue::Int(n[0]),
                JValue::Int(n[1]),
                JValue::Int(n[2]),
                JValue::Object(&t),
            ],
        );
        if r.is_err() {
            env.exception_clear();
        }
        r.map(|_| ())
    });
    if let Err(e) = r {
        log::warn!("écrans (Android) : ordre {quoi:?} (onglet {id}) : {e}");
        // (v529) Dit sous le réticule quand la télé n'a pas d'image (`screen::sans_page`).
        crate::screen::souci_navigateur(format!("le WebView ne répond pas ({e})"));
    }
}

/// Enregistre les méthodes natives de `Jeu` (les questions de `Ecrans.java`).
fn enregistrer() -> Result<(), String> {
    crate::mobile::java_activite(|env, activite| {
        let classe = env.get_object_class(&activite)?;
        // SAFETY : chaque pointeur est une fonction `extern "system"` de ce module, dont les
        // paramètres suivent la signature Java donnée à côté (méthodes statiques : la classe en
        // deuxième).
        let methodes = unsafe {
            [
                NativeMethod::from_raw_parts(
                    jni_str!("ecransNavigation"),
                    jni_str!("(ILjava/lang/String;ZZ)Ljava/lang/String;"),
                    ecrans_navigation as *mut c_void,
                ),
                NativeMethod::from_raw_parts(
                    jni_str!("ecransRessource"),
                    jni_str!("(ILjava/lang/String;Z)Ljava/lang/String;"),
                    ecrans_ressource as *mut c_void,
                ),
                NativeMethod::from_raw_parts(
                    jni_str!("ecransMessage"),
                    jni_str!("(ILjava/lang/String;Ljava/lang/String;)V"),
                    ecrans_message as *mut c_void,
                ),
                NativeMethod::from_raw_parts(
                    jni_str!("ecransHistorique"),
                    jni_str!("(IZZ)V"),
                    ecrans_historique as *mut c_void,
                ),
                NativeMethod::from_raw_parts(
                    jni_str!("ecransImage"),
                    jni_str!("(ILjava/nio/ByteBuffer;III)V"),
                    ecrans_image as *mut c_void,
                ),
                NativeMethod::from_raw_parts(
                    jni_str!("ecransTombe"),
                    jni_str!("(I)V"),
                    ecrans_tombe as *mut c_void,
                ),
            ]
        };
        // SAFETY : voir plus haut.
        let r = unsafe { env.register_native_methods(&classe, &methodes) };
        if r.is_err() {
            env.exception_clear();
        }
        r
    })
}

/// `Jeu.ecransNavigation(id, url, principale, redirige)` : peut-elle s'ouvrir ?
extern "system" fn ecrans_navigation<'local>(
    mut env: EnvUnowned<'local>,
    _classe: JClass<'local>,
    id: jint,
    url: JString<'local>,
    principale: jboolean,
    redirige: jboolean,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString<'local>, jni::errors::Error> {
        let url = url.try_to_string(env)?;
        let r = match hote() {
            None => NON.to_string(),
            Some(h) => match naviguer(&h, id as u32, &url, principale, redirige) {
                Decision::Oui => OUI.to_string(),
                Decision::Ailleurs(neuf) => format!("o{neuf}"),
                Decision::Non => NON.to_string(),
            },
        };
        env.new_string(r)
    })
    .resolve::<LogErrorAndDefault>()
}

/// `Jeu.ecransRessource(id, url, principale)` : peut-elle se charger ? (Sur un fil du WebView.)
extern "system" fn ecrans_ressource<'local>(
    mut env: EnvUnowned<'local>,
    _classe: JClass<'local>,
    id: jint,
    url: JString<'local>,
    principale: jboolean,
) -> JString<'local> {
    env.with_env(|env| -> Result<JString<'local>, jni::errors::Error> {
        let url = url.try_to_string(env)?;
        let r = match hote() {
            None => NON.to_string(),
            Some(h) => match ressource(&h, id as u32, &url, principale) {
                Ok(None) => OUI.to_string(),
                Ok(Some(html)) => format!("h{html}"),
                Err(()) => NON.to_string(),
            },
        };
        env.new_string(r)
    })
    .resolve::<LogErrorAndDefault>()
}

/// `Jeu.ecransMessage(id, texte, source)` : ce que disent les scripts de la page.
extern "system" fn ecrans_message<'local>(
    mut env: EnvUnowned<'local>,
    _classe: JClass<'local>,
    id: jint,
    texte: JString<'local>,
    source: JString<'local>,
) {
    env.with_env(|env| -> Result<(), jni::errors::Error> {
        let texte = texte.try_to_string(env)?;
        let source = source.try_to_string(env)?;
        if let Some(h) = hote() {
            let id = id as u32;
            if let Ok(mut e) = h.etat.lock() {
                proto::message_vers_jeu(id, &texte, &source, &h.out, &mut e.pubs, &|d| {
                    log::info!("écrans (Android) : onglet {id} : lecteur : {d}")
                });
            }
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// `Jeu.ecransHistorique(id, arriere, avant)` : pages précédente et suivante.
extern "system" fn ecrans_historique<'local>(
    _env: EnvUnowned<'local>,
    _classe: JClass<'local>,
    id: jint,
    arriere: jboolean,
    avant: jboolean,
) {
    if let Some(h) = hote() {
        let bits = u32::from(arriere) | (u32::from(avant) << 1);
        proto::push_event(&h.out, *b"MLBH", id as u32, bits, Vec::new());
    }
}

/// `Jeu.ecransImage(id, pixels, largeur, hauteur, pas)` : une image de la page (RGBA, `pas`
/// octets par ligne), copiée pour le jeu en BGRA, pas plus vite que les images par seconde de
/// l'onglet. (Sur le fil des images de `Ecrans.java` ; le tampon n'est valable que pendant cet
/// appel.)
extern "system" fn ecrans_image<'local>(
    mut env: EnvUnowned<'local>,
    _classe: JClass<'local>,
    id: jint,
    pixels: JByteBuffer<'local>,
    largeur: jint,
    hauteur: jint,
    pas: jint,
) {
    env.with_env(|env| -> Result<(), jni::errors::Error> {
        let Some(h) = hote() else { return Ok(()) };
        let id = id as u32;
        let derniere = h
            .etat
            .lock()
            .ok()
            .and_then(|e| e.derniere.get(&id).copied());
        if !proto::frame_due(&h.out, id, derniere) {
            return Ok(());
        }
        let adresse = env.get_direct_buffer_address(&pixels)?;
        let taille = env.get_direct_buffer_capacity(&pixels)?;
        let (w, hh, pas) = (
            largeur.max(0) as usize,
            hauteur.max(0) as usize,
            pas.max(0) as usize,
        );
        if adresse.is_null() || !image_valable(w, hh, pas, taille) {
            return Ok(());
        }
        // SAFETY : `adresse` est le début du tampon direct de l'image, de `taille` octets
        // (vérifié : chaque ligne y tient), valable pendant cet appel (l'image est fermée après).
        let src = unsafe { std::slice::from_raw_parts(adresse as *const u8, taille) };
        let px = bgra(src, w, hh, pas);
        proto::push_frame(&h.out, id, w as u32, hh as u32, px);
        if let Ok(mut e) = h.etat.lock() {
            e.derniere.insert(id, Instant::now());
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// `Jeu.ecransTombe(id)` : le Chromium d'Android est tombé (l'onglet est fermé côté Java). Le
/// jeu voit le navigateur s'arrêter et le relance, comme sous Windows.
extern "system" fn ecrans_tombe<'local>(
    _env: EnvUnowned<'local>,
    _classe: JClass<'local>,
    id: jint,
) {
    log::warn!(
        "écrans (Android) : onglet {id} : le moteur des pages est tombé, arrêt (le jeu relance)"
    );
    crate::screen::souci_navigateur("le moteur des pages du WebView est tombé");
    if let Some(h) = hote() {
        fermer_sortie(&h.out);
    }
}
