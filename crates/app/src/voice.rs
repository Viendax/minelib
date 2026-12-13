//! Chat vocal en jeu : micro (maintenir la touche « Micro »), chiffrement de bout en bout
//! (`minelib_net::voice`) et lecture des autres joueurs, chacun à son volume.
//!
//! FPS : on parle à ses coéquipiers. Construction : aux joueurs proches (le son baisse
//! avec la distance). La clé de voix n'est donnée qu'à eux : ni le relais, ni l'hôte, ni
//! les garants ne peuvent écouter.
//!
//! (v476) FPS : la voix va de joueur à joueur, par le nœud de voix de chacun
//! (`minelib_p2p::voix` : anonyme, seulement les serveurs relais d'iroh), plus par le relais
//! de la partie (la connexion du PC de l'hôte, que se partagent les mises à jour de tous ses
//! invités) ; et plus légère (`VoiceMsg::Light`), même quand elle passe encore par le relais.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use minelib_net::proto::Request;
use minelib_net::transport::{self, Inbound};
use minelib_net::voice::{self, Identity, VoiceMsg, FRAME, RATE};
use minelib_p2p::voix::VoiceNode;

/// Clé publique donnée à chaque nouveau voisin tout de suite, puis redonnée toutes les…
/// (v136 : avant, à tous les voisins toutes les 3 s ; dans une foule, le relais du monde
/// passait son temps à transmettre ces bonjours.)
const HELLO_EVERY: f32 = 30.0;
/// Un joueur « parle » encore tant qu'un paquet est arrivé depuis…
const SPEAKING_S: f32 = 0.3;
/// (v356) Vitesse à laquelle le niveau d'une voix redescend (par seconde).
const LEVEL_FALL: f32 = 2.5;

/// (v356) À quel point une voix est forte (0..1) d'après un paquet : sa puissance en décibels
/// (pleine échelle), de -55 dB (rien) à -12 dB (très fort).
pub fn loudness(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum: f64 = pcm.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    let rms = (sum / pcm.len() as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    ((db + 55.0) / 43.0).clamp(0.0, 1.0) as f32
}
/// Construction (v137) : un message peut se perdre en route (un joueur pas encore relié au
/// relais de région de celui qui parle). Paquets reçus sans la clé pour les lire, ou
/// auditeur dont on n'a pas la clé publique : on le lui demande (`VoiceMsg::Ask`), au plus
/// toutes les…
const ASK_EVERY: f32 = 2.0;
/// On répond à une demande (bonjour, et clé de voix si l'on a parlé depuis moins de
/// `TALK_RECENT`) au plus toutes les…
const ANSWER_EVERY: f32 = 1.0;
const TALK_RECENT: f32 = 5.0;
/// (v388) Mon micro (l'objet) est redit aux voisins toutes les… tant que je le tiens (et tout
/// de suite quand il change) ; celui d'un autre est oublié sans nouvelles depuis…
const MIC_EVERY: f32 = 2.0;
const MIC_FORGET: f32 = 6.0;

/// (v388) Le micro (l'objet) d'un joueur : allumé ou non, et son volume (0 à
/// `voice::MIC_STEPS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicState {
    pub on: bool,
    pub step: u8,
}

/// Micro ouvert (échantillons mono, à la fréquence du périphérique).
///
/// (v473) Il s'ouvre et se ferme sur un fil à lui (« micro ») : l'ouvrir peut prendre un tiers
/// de seconde et plus (un casque Bluetooth passe en mains libres : 352 ms chez Viendax le
/// 7 décembre, l'image figée d'autant à son premier appui sur Parler et les touches en retard
/// ensuite), le fermer aussi. Le jeu ne l'attend jamais : il lit ce que le micro a reçu.
struct Mic {
    shared: Arc<MicShared>,
    /// Lâché (le micro n'est plus voulu), le fil du micro ferme le flux et s'arrête.
    _keep: Sender<()>,
}

/// Ce que le fil du micro partage avec le jeu.
#[derive(Default)]
struct MicShared {
    /// Échantillons reçus (2 s au plus en attente).
    buf: Mutex<Vec<f32>>,
    /// Fréquence du micro : 0 tant qu'il s'ouvre.
    rate: AtomicU32,
    /// Il n'a pas pu s'ouvrir.
    failed: AtomicBool,
}

/// Ouvre le micro, sur le fil du micro : ce qui le garde ouvert (lâché sur ce fil quand le
/// micro n'est plus voulu) et sa fréquence. (Essais : un micro lent à s'ouvrir ou à se fermer.)
type MicOpener = fn(&Arc<MicShared>) -> Option<(Box<dyn std::any::Any>, u32)>;

impl Mic {
    /// Lance l'ouverture sur le fil du micro et rend la main aussitôt (`None` : le fil n'a pas
    /// pu partir).
    fn start(open: MicOpener) -> Option<Mic> {
        let shared = Arc::new(MicShared::default());
        let (keep, released) = std::sync::mpsc::channel::<()>();
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("micro".into())
            .spawn(move || {
                let t = std::time::Instant::now();
                let opened = open(&theirs).filter(|o| o.1 > 0);
                let Some((stream, rate)) = opened else {
                    theirs.failed.store(true, Ordering::Release);
                    log::warn!(
                        "aucun micro utilisable (su en {} ms, sur le fil du micro)",
                        t.elapsed().as_millis()
                    );
                    return;
                };
                theirs.rate.store(rate, Ordering::Release);
                log::info!(
                    "micro ouvert ({rate} Hz) en {} ms, sur son fil : le jeu ne l'a pas attendu",
                    t.elapsed().as_millis()
                );
                // Ouvert tant que le jeu garde son `Mic` (rien n'est envoyé : seule la fin compte).
                let _ = released.recv();
                let t = std::time::Instant::now();
                drop(stream);
                log::info!("micro fermé en {} ms, sur son fil", t.elapsed().as_millis());
            })
            .ok()?;
        Some(Mic {
            shared,
            _keep: keep,
        })
    }

    /// Fréquence du micro (0 : il s'ouvre encore).
    fn rate(&self) -> u32 {
        self.shared.rate.load(Ordering::Acquire)
    }

    fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    /// Ce que le micro a reçu depuis la dernière fois.
    fn take(&self) -> Vec<f32> {
        self.shared
            .buf
            .lock()
            .map(|mut b| std::mem::take(&mut *b))
            .unwrap_or_default()
    }
}

/// Micro choisi (nom du périphérique ; vide : celui par défaut du système), changements
/// (le micro ouvert est rouvert), et volume du micro (gain, en bits d'un `f32`).
static INPUT: Mutex<String> = Mutex::new(String::new());
static INPUT_GEN: AtomicU32 = AtomicU32::new(0);
static MIC_GAIN: AtomicU32 = AtomicU32::new(0x3f80_0000);

/// Micros du système (noms des périphériques), dans l'ordre où il les donne.
pub fn input_devices() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// Choisit le micro (vide : celui par défaut du système) : rouvert au prochain appui.
pub fn set_input(name: &str) {
    if let Ok(mut i) = INPUT.lock() {
        if *i != name {
            *i = name.to_string();
            INPUT_GEN.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Volume du micro : gain appliqué à ce qu'on envoie (1 : tel quel, 0 à 2).
pub fn set_mic_gain(gain: f32) {
    MIC_GAIN.store(gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
}

fn mic_gain() -> f32 {
    f32::from_bits(MIC_GAIN.load(Ordering::Relaxed))
}

/// Le vrai micro (voir `MicOpener`) : jamais sur le fil des images.
fn open_mic(shared: &Arc<MicShared>) -> Option<(Box<dyn std::any::Any>, u32)> {
    let host = cpal::default_host();
    let name = INPUT.lock().map(|i| i.clone()).unwrap_or_default();
    let chosen = (!name.is_empty())
        .then(|| {
            host.input_devices()
                .ok()?
                .find(|d| d.name().ok().as_deref() == Some(name.as_str()))
        })
        .flatten();
    if !name.is_empty() && chosen.is_none() {
        log::warn!("micro « {name} » introuvable : celui par défaut");
    }
    let dev = match chosen {
        Some(d) => d,
        None => host.default_input_device()?,
    };
    let cfg = dev.default_input_config().ok()?;
    let channels = cfg.channels() as usize;
    let rate = cfg.sample_rate().0;
    let push = {
        let shared = shared.clone();
        move |mono: &mut dyn Iterator<Item = f32>| {
            if let Ok(mut b) = shared.buf.lock() {
                b.extend(mono);
                // Pas plus de 2 s en attente.
                let max = rate as usize * 2;
                if b.len() > max {
                    let cut = b.len() - max;
                    b.drain(..cut);
                }
            }
        }
    };
    let err = |e| log::warn!("micro : {e}");
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => {
            let push = push.clone();
            dev.build_input_stream(
                &cfg.config(),
                move |d: &[f32], _: &_| {
                    push(
                        &mut d
                            .chunks(channels)
                            .map(|c| c.iter().sum::<f32>() / channels as f32),
                    )
                },
                err,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let push = push.clone();
            dev.build_input_stream(
                &cfg.config(),
                move |d: &[i16], _: &_| {
                    push(&mut d.chunks(channels).map(|c| {
                        c.iter().map(|&s| s as f32 / 32768.0).sum::<f32>() / channels as f32
                    }))
                },
                err,
                None,
            )
        }
        cpal::SampleFormat::U16 => dev.build_input_stream(
            &cfg.config(),
            move |d: &[u16], _: &_| {
                push(&mut d.chunks(channels).map(|c| {
                    c.iter()
                        .map(|&s| (s as f32 - 32768.0) / 32768.0)
                        .sum::<f32>()
                        / channels as f32
                }))
            },
            err,
            None,
        ),
        _ => return None,
    }
    .ok()?;
    stream.play().ok()?;
    Some((Box::new(stream), rate))
}

/// Rééchantillonnage vers 16 kHz (interpolation linéaire), morceau après morceau de ce que
/// le micro a reçu. (v519) D'un morceau au suivant, rien ne se perd : avant, l'écart entre le
/// dernier échantillon d'un morceau et le premier du suivant sautait (un échantillon de moins
/// par image du jeu, la voix un rien plus rapide et plus aiguë qu'en vrai : 0,2 % à 48 kHz et
/// 144 images par seconde ; plus le micro rend de petits morceaux, plus c'était).
#[derive(Default)]
struct Resampler {
    /// Où tombe le prochain échantillon à rendre, compté depuis `last` (la suite des
    /// échantillons reçus : `last`, puis le morceau ; sans `last`, le morceau).
    phase: f64,
    /// Le dernier échantillon du morceau d'avant.
    last: Option<f32>,
}

impl Resampler {
    fn run(&mut self, input: &[f32], from: u32) -> Vec<f32> {
        if from == RATE {
            self.last = input.last().copied().or(self.last);
            return input.to_vec();
        }
        if input.is_empty() {
            return Vec::new();
        }
        let step = from as f64 / RATE as f64;
        let head = usize::from(self.last.is_some());
        let n = head + input.len();
        let last = self.last.unwrap_or(0.0);
        let at = |k: usize| if k < head { last } else { input[k - head] };
        let mut out = Vec::new();
        while (self.phase as usize) + 1 < n {
            let i = self.phase as usize;
            let f = (self.phase - i as f64) as f32;
            out.push(at(i) * (1.0 - f) + at(i + 1) * f);
            self.phase += step;
        }
        // La suite repart du dernier échantillon de ce morceau.
        self.phase -= (n - 1) as f64;
        self.last = input.last().copied();
        out
    }
}

/// Construction : numéro de voix d'un joueur, tiré de son pseudo (le même partout : par le
/// relais du monde comme par n'importe quel relais de région).
pub fn key_of(pseudo: &str) -> u64 {
    // FNV-1a.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    // (v408) Octet par octet, sans recopier le pseudo en minuscules (le même nombre).
    for b in pseudo.bytes() {
        h ^= b.to_ascii_lowercase() as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Construction : de quoi signer mon bonjour (clé du compte, son certificat, monde), et
/// vérifier ceux des autres (clé du relais du monde, monde).
pub struct Signer {
    pub key: minelib_net::ed25519_dalek::SigningKey,
    pub cert: minelib_net::sovereign::Cert,
    pub room: u64,
}

/// (v476) FPS : la voix entre coéquipiers de joueur à joueur (voir le module). Décision de
/// Viendax du 7 décembre 2026 : « la voix va directement de joueur à joueur (par iroh, sans
/// adresse IP), avec un son plus léger : plus rien sur la connexion de l'hôte » ; et « la voix
/// d'abord » : elle s'allège avant qu'un joueur passe sous 128 mises à jour par seconde (le
/// son léger part aussi par le relais, à qui le comprend).
struct Direct {
    /// Le nœud de voix, lancé sur un fil à part : là quand il est prêt.
    node: Arc<Mutex<Option<VoiceNode>>>,
    /// Les nœuds de voix des autres (`VoiceMsg::Node`, par le relais) : ceux-là comprennent
    /// aussi le son léger.
    nodes: HashMap<u64, [u8; 32]>,
    /// Mon nœud redit à chaque coéquipier : temps avant de le redire.
    said: HashMap<u64, f32>,
    /// Les nœuds de voix des coéquipiers donnés au nœud la dernière fois.
    peers: Vec<[u8; 32]>,
    /// Le son qui attend de former un paquet léger (16 kHz).
    light: Vec<i16>,
    /// Ce qui a été dit au journal : (liés de joueur à joueur, coéquipiers qui ont un nœud,
    /// coéquipiers), et depuis quand le nœud est prêt (rien n'est dit avant `DIRECT_SAID_AFTER`
    /// : le temps que les coéquipiers disent le leur et que les liens s'ouvrent).
    logged: (usize, usize, usize),
    ready_for: f32,
}

/// (v476) Voir `Direct::ready_for`.
const DIRECT_SAID_AFTER: f32 = 10.0;

impl Direct {
    fn new(node: Arc<Mutex<Option<VoiceNode>>>) -> Self {
        Self {
            node,
            nodes: HashMap::new(),
            said: HashMap::new(),
            peers: Vec::new(),
            light: Vec::new(),
            logged: (0, 0, 0),
            ready_for: 0.0,
        }
    }
}

pub struct Voice {
    link: Sender<Inbound>,
    /// Construction (v137) : les messages ne partent pas d'ici, ils attendent que la partie
    /// les achemine (par pseudo, par le relais de région ou le relais du monde).
    out: Option<Vec<(Vec<u64>, Vec<u8>)>>,
    signer: Option<Signer>,
    /// Clé du relais du monde et monde : un bonjour qui arrive par un relais de région doit
    /// être signé par la clé du compte de celui qui le dit.
    verify: Option<([u8; 32], u64)>,
    id: Identity,
    /// Clés publiques des autres.
    pubkeys: HashMap<u64, [u8; 32]>,
    my_key: [u8; 32],
    epoch: u32,
    seq: u32,
    /// Qui a ma clé actuelle.
    given: HashSet<u64>,
    /// Un auditeur est parti : la clé doit changer (dès que `rekey_wait` est écoulé).
    rekey_due: bool,
    rekey_wait: f32,
    /// Clés de voix des autres : (époque, clé).
    theirs: HashMap<u64, (u32, [u8; 32])>,
    /// Bonjour (ma clé publique) déjà donné à chacun : temps avant de le redonner.
    hello: HashMap<u64, f32>,
    /// À qui demander bonjour et clé (paquets reçus sans pouvoir les lire, auditeur sans
    /// clé publique), temps avant de pouvoir redemander à chacun, et avant de répondre
    /// encore à chacun.
    missing: HashSet<u64>,
    asked: HashMap<u64, f32>,
    answered: HashMap<u64, f32>,
    /// Temps depuis mon dernier paquet de voix.
    since_talk: f32,
    mic: Option<Mic>,
    mic_failed: bool,
    /// (v473) Ce qui ouvre le micro, sur son fil (`open_mic` ; essais : un faux micro).
    mic_open: MicOpener,
    /// Choix du micro pour lequel `mic` a été ouvert (voir `set_input`).
    mic_gen: u32,
    pending: Vec<f32>,
    resampler: Resampler,
    /// Ce jeu émet en ce moment.
    pub talking: bool,
    /// Qui parle (temps depuis le dernier paquet).
    pub speaking: HashMap<u64, f32>,
    /// (v356) À quel point chacun parle fort (0..1, d'après ce qu'on reçoit de lui, avant le
    /// volume qu'on lui a choisi) : monte tout de suite, redescend doucement.
    pub levels: HashMap<u64, f32>,
    /// (v388) Mon micro en main (`None` : pas en main), ce que les voisins en savent déjà, et
    /// le temps avant de le leur redire.
    my_mic: Option<MicState>,
    mic_said: Option<Option<MicState>>,
    mic_in: f32,
    /// (v388) Le micro des autres (en main), et depuis quand on n'en a pas de nouvelles.
    mics: HashMap<u64, (MicState, f32)>,
    /// (v388) Ceux dont la voix passe aussi par des haut-parleurs (micro allumé, haut-parleurs
    /// près d'eux) : leurs paquets partent aussi vers `audio::pa_feed`.
    pa: HashSet<u64>,
    /// (v476) FPS : la voix de joueur à joueur (`direct_voice`), et le dernier paquet léger
    /// joué de chacun (époque, numéro : par ce chemin, un paquet peut en doubler un autre ; le
    /// plus vieux est jeté).
    direct: Option<Direct>,
    light_last: HashMap<u64, (u32, u32)>,
    /// Essais : paquets de voix reçus et déchiffrés, et de qui (depuis le début) ; (v476)
    /// paquets légers reçus de joueur à joueur.
    #[cfg(test)]
    pub direct_frames: usize,
    #[cfg(test)]
    pub frames: usize,
    #[cfg(test)]
    pub heard: HashSet<u64>,
}

/// Temps minimal entre deux changements de clé (s), selon le nombre d'auditeurs. Quand un
/// auditeur ne doit plus entendre, la clé change : aussitôt ou presque en petit groupe
/// (une équipe de FPS, quelques voisins), où cela ne coûte rien ; dans une foule, chaque
/// changement renvoie la clé à tous, alors on les espace (un relais malveillant garderait
/// l'ancien auditeur à l'écoute ce temps-là au plus).
fn rekey_gap(listeners: usize) -> f32 {
    match listeners {
        0..=16 => 0.5,
        17..=64 => 2.0,
        _ => 10.0,
    }
}

impl Voice {
    pub fn new(link: Sender<Inbound>) -> Self {
        Self {
            link,
            out: None,
            signer: None,
            verify: None,
            id: Identity::new(),
            pubkeys: HashMap::new(),
            my_key: voice::new_voice_key(),
            epoch: 1,
            seq: 0,
            given: HashSet::new(),
            rekey_due: false,
            rekey_wait: 0.0,
            theirs: HashMap::new(),
            hello: HashMap::new(),
            missing: HashSet::new(),
            asked: HashMap::new(),
            answered: HashMap::new(),
            since_talk: f32::MAX,
            mic: None,
            mic_failed: false,
            mic_open: open_mic,
            mic_gen: INPUT_GEN.load(Ordering::Relaxed),
            pending: Vec::new(),
            resampler: Resampler::default(),
            talking: false,
            speaking: HashMap::new(),
            levels: HashMap::new(),
            my_mic: None,
            mic_said: None,
            mic_in: 0.0,
            mics: HashMap::new(),
            pa: HashSet::new(),
            direct: None,
            light_last: HashMap::new(),
            #[cfg(test)]
            direct_frames: 0,
            #[cfg(test)]
            frames: 0,
            #[cfg(test)]
            heard: HashSet::new(),
        }
    }

    /// Essais : un paquet de voix (du silence) à ceux qui ont ma clé, comme si je parlais.
    #[cfg(test)]
    pub fn talk_once(&mut self) {
        self.speak(&[0i16; FRAME]);
    }

    /// (v476) FPS : ma voix part de joueur à joueur vers les coéquipiers qui le peuvent, en son
    /// léger (voir `Direct`). Une fois par partie : le nœud de voix se lance sur un fil à part.
    pub fn direct_voice(&mut self) {
        if self.direct.is_some() {
            return;
        }
        let node: Arc<Mutex<Option<VoiceNode>>> = Arc::default();
        let slot = Arc::clone(&node);
        let started = std::thread::Builder::new()
            .name("voix-noeud".into())
            .spawn(move || match VoiceNode::start() {
                Ok(n) => {
                    log::info!(
                        "voix (FPS) : nœud de voix prêt (serveurs relais d'iroh seulement, sans \
                         adresse IP)"
                    );
                    if let Ok(mut s) = slot.lock() {
                        *s = Some(n);
                    }
                }
                Err(e) => log::warn!("voix (FPS) : pas de nœud de voix ({e}) : par le relais"),
            });
        if started.is_err() {
            log::warn!("voix (FPS) : pas de nœud de voix : par le relais");
        }
        self.direct = Some(Direct::new(node));
    }

    /// Essais : la voix de joueur à joueur, par un nœud de voix sur cette machine seulement.
    #[cfg(test)]
    pub fn direct_voice_local(&mut self, net: &minelib_p2p::LocalNet) {
        let node = VoiceNode::start_local(net).expect("nœud de voix");
        self.direct = Some(Direct::new(Arc::new(Mutex::new(Some(node)))));
    }

    /// (v476) FPS : mon nœud de voix dit à chaque coéquipier par le relais, tout de suite puis
    /// toutes les `HELLO_EVERY` secondes ; le nœud ne prend que les nœuds de mes coéquipiers.
    fn tend_direct(&mut self, dt: f32, everyone: &[u64], listeners: &[u64]) {
        let Some(d) = &mut self.direct else { return };
        let near: HashSet<u64> = everyone.iter().copied().collect();
        d.nodes.retain(|p, _| near.contains(p));
        let guard = d.node.lock().unwrap_or_else(|e| e.into_inner());
        let Some(n) = guard.as_ref() else { return };
        let id = n.id();
        let set: HashSet<u64> = listeners.iter().copied().collect();
        d.said.retain(|p, _| set.contains(p));
        let mut due = Vec::new();
        for &l in listeners {
            let t = d.said.entry(l).or_insert(0.0);
            *t -= dt;
            if *t <= 0.0 {
                *t = HELLO_EVERY;
                due.push(l);
            }
        }
        let mut peers: Vec<[u8; 32]> = listeners.iter().filter_map(|l| d.nodes.get(l).copied()).collect();
        peers.sort_unstable();
        if peers != d.peers {
            n.set_peers(&peers);
            d.peers = peers;
        }
        // Journal : quand le compte change.
        let linked = n.linked();
        let have = listeners.iter().filter(|l| d.nodes.contains_key(l)).count();
        let direct = listeners
            .iter()
            .filter(|l| d.nodes.get(l).is_some_and(|x| linked.contains(x)))
            .count();
        let count = (direct, have, listeners.len());
        drop(guard);
        d.ready_for += dt;
        if count != d.logged && d.ready_for >= DIRECT_SAID_AFTER {
            d.logged = count;
            log::info!(
                "voix (FPS) : de joueur à joueur avec {direct} coéquipier(s) sur {} ; par le \
                 relais : {} en son léger, {} sans nœud de voix (un jeu d'avant)",
                count.2,
                have - direct,
                count.2 - have,
            );
        }
        self.send(due, &VoiceMsg::Node { id });
    }

    /// (v476) FPS : les paquets reçus de joueur à joueur depuis la dernière fois : (joueur,
    /// paquet). À passer à `receive_direct`.
    pub fn take_direct(&mut self) -> Vec<(u64, Vec<u8>)> {
        let Some(d) = &self.direct else {
            return Vec::new();
        };
        let got = match d.node.lock().map(|n| n.as_ref().map(|n| n.take())) {
            Ok(Some(got)) => got,
            _ => return Vec::new(),
        };
        got.into_iter()
            .filter_map(|(node, data)| {
                d.nodes
                    .iter()
                    .find(|(_, n)| **n == node)
                    .map(|(p, _)| (*p, data))
            })
            .collect()
    }

    /// (v476) Un paquet reçu de joueur à joueur (`take_direct`) : seulement de la voix (le
    /// reste passe par le relais), jouée au volume `gain`.
    pub fn receive_direct(&mut self, from: u64, data: &[u8], gain: f32) {
        if let Some(VoiceMsg::Light { epoch, seq, ct }) = minelib_net::game::decode::<VoiceMsg>(data)
        {
            #[cfg(test)]
            {
                self.direct_frames += 1;
            }
            self.play_light(from, epoch, seq, &ct, gain);
        }
    }

    /// Un paquet de 20 ms de ma voix, à ceux qui ont ma clé : (v476) en son léger à qui le
    /// comprend (de joueur à joueur si le lien est ouvert, sinon par le relais), comme avant
    /// aux autres.
    fn speak(&mut self, frame: &[i16]) {
        self.since_talk = 0.0;
        let to: Vec<u64> = self.given.iter().copied().collect();
        let (light, full): (Vec<u64>, Vec<u64>) = to
            .into_iter()
            .partition(|p| self.direct.as_ref().is_some_and(|d| d.nodes.contains_key(p)));
        if !full.is_empty() {
            let plain = voice::encode(frame);
            self.seq += 1;
            let ct = voice::encrypt(&self.my_key, self.epoch, self.seq, &plain);
            self.send(
                full,
                &VoiceMsg::Frame {
                    epoch: self.epoch,
                    seq: self.seq,
                    ct,
                },
            );
        }
        let Some(d) = &mut self.direct else { return };
        if light.is_empty() {
            d.light.clear();
            return;
        }
        d.light.extend_from_slice(frame);
        if d.light.len() >= voice::LIGHT {
            self.send_light(&light);
        }
    }

    /// (v476) Micro lâché : le son léger en attente part, complété de silence.
    fn flush_light(&mut self) {
        let Some(d) = &self.direct else { return };
        if d.light.is_empty() {
            return;
        }
        let to: Vec<u64> = self
            .given
            .iter()
            .copied()
            .filter(|p| d.nodes.contains_key(p))
            .collect();
        self.send_light(&to);
    }

    /// (v476) Un paquet léger (le son en attente, `voice::LIGHT` échantillons au plus) à `to` :
    /// de joueur à joueur si le lien est ouvert, sinon par le relais.
    fn send_light(&mut self, to: &[u64]) {
        let Some(d) = &mut self.direct else { return };
        let n = d.light.len().min(voice::LIGHT);
        let samples: Vec<i16> = d.light.drain(..n).collect();
        if to.is_empty() {
            return;
        }
        let plain = voice::encode_light(&samples);
        self.seq += 1;
        let ct = voice::encrypt(&self.my_key, self.epoch, self.seq, &plain);
        let data = minelib_net::game::encode(&VoiceMsg::Light {
            epoch: self.epoch,
            seq: self.seq,
            ct,
        });
        let mut relay = Vec::new();
        if let Some(d) = &self.direct {
            let guard = d.node.lock().unwrap_or_else(|e| e.into_inner());
            for &p in to {
                let sent = match (guard.as_ref(), d.nodes.get(&p)) {
                    (Some(n), Some(id)) => n.send(*id, &data),
                    _ => false,
                };
                if !sent {
                    relay.push(p);
                }
            }
        }
        self.send_data(relay, data);
    }

    /// Clés publiques connues des autres, clés de voix reçues d'eux.
    #[cfg(test)]
    pub fn known(&self) -> (usize, usize) {
        (self.pubkeys.len(), self.theirs.len())
    }

    /// Construction : les messages attendent d'être acheminés par la partie (`take_out`).
    pub fn route_by_pseudo(&mut self) {
        self.out.get_or_insert_with(Vec::new);
    }

    /// Construction : ce qui attend d'être acheminé (numéros de voix, message).
    pub fn take_out(&mut self) -> Vec<(Vec<u64>, Vec<u8>)> {
        self.out.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Construction : mon bonjour signé avec la clé de mon compte.
    pub fn set_signer(&mut self, signer: Signer) {
        if self.signer.as_ref().is_none_or(|s| s.cert != signer.cert) {
            // (Nouveau certificat : ma clé publique repart signée.)
            self.hello.clear();
        }
        self.signer = Some(signer);
    }

    /// Construction : vérifier les bonjours avec la clé du relais du monde `root`.
    pub fn set_verify(&mut self, root: [u8; 32], room: u64) {
        self.verify = Some((root, room));
    }

    fn send(&mut self, to: Vec<u64>, msg: &VoiceMsg) {
        if to.is_empty() {
            return;
        }
        self.send_data(to, minelib_net::game::encode(msg));
    }

    fn send_data(&mut self, to: Vec<u64>, data: Vec<u8>) {
        if to.is_empty() {
            return;
        }
        if let Some(out) = &mut self.out {
            out.push((to, data));
            return;
        }
        transport::push(&self.link, &Request::Voice { to, data });
    }

    /// Mon bonjour : signé si je peux (construction), sinon ma seule clé publique.
    fn hello_msg(&self) -> VoiceMsg {
        match &self.signer {
            Some(s) => voice::signed_hello(&s.key, s.cert.clone(), s.room, self.id.public),
            None => VoiceMsg::Hello {
                pubkey: self.id.public,
            },
        }
    }

    /// (v388) Mon micro (l'objet) : en main (`Some`), allumé ou non, son volume ; dit aux
    /// voisins (voir `MIC_EVERY`).
    pub fn set_mic(&mut self, mic: Option<MicState>) {
        self.my_mic = mic;
    }

    /// (v388) Le micro que tient `who` (`None` : pas de micro en main, ou pas de nouvelles).
    pub fn mic_of(&self, who: u64) -> Option<MicState> {
        self.mics.get(&who).map(|m| m.0)
    }

    /// (v388) Ceux dont la voix passe aussi par des haut-parleurs (voir `audio::pa_feed`).
    pub fn set_pa(&mut self, who: HashSet<u64>) {
        self.pa = who;
    }

    /// (v388) Mon micro dit aux voisins `everyone` : quand il change (pris, posé, allumé,
    /// éteint, son volume), et toutes les `MIC_EVERY` secondes tant que je le tiens (les
    /// nouveaux venus l'apprennent ainsi) ; posé, une fois.
    fn say_mic(&mut self, dt: f32, everyone: &[u64]) {
        self.mic_in -= dt;
        // (Jamais tenu : rien à dire.)
        let said = self.mic_said.unwrap_or(None);
        let changed = said != self.my_mic;
        if !changed && (self.my_mic.is_none() || self.mic_in > 0.0) {
            return;
        }
        self.mic_in = MIC_EVERY;
        self.mic_said = Some(self.my_mic);
        let msg = match self.my_mic {
            Some(m) => VoiceMsg::Mic { held: true, on: m.on, step: m.step },
            None => VoiceMsg::Mic { held: false, on: false, step: 0 },
        };
        self.send(everyone.to_vec(), &msg);
    }

    /// À chaque image. `everyone` : tous les joueurs de la partie (clé publique) ;
    /// `listeners` : ceux qui doivent m'entendre ; `ptt` : touche Micro maintenue.
    pub fn update(&mut self, dt: f32, everyone: &[u64], listeners: &[u64], ptt: bool) {
        // (v388) Les micros des autres : oubliés sans nouvelles ; le mien, dit aux voisins.
        for m in self.mics.values_mut() {
            m.1 += dt;
        }
        self.mics.retain(|_, m| m.1 < MIC_FORGET);
        self.say_mic(dt, everyone);
        for t in self.speaking.values_mut() {
            *t += dt;
        }
        self.speaking.retain(|_, t| *t < SPEAKING_S);
        // (v356) Le niveau de chacun redescend (en ~0,4 s de tout à rien).
        for l in self.levels.values_mut() {
            *l = (*l - dt * LEVEL_FALL).max(0.0);
        }
        self.levels.retain(|_, l| *l > 0.0);
        // Ma clé publique : à chaque nouveau voisin, puis de temps en temps.
        let near: HashSet<u64> = everyone.iter().copied().collect();
        self.hello.retain(|p, _| near.contains(p));
        let mut due = Vec::new();
        for &p in everyone {
            let t = self.hello.entry(p).or_insert(0.0);
            *t -= dt;
            if *t <= 0.0 {
                *t = HELLO_EVERY;
                due.push(p);
            }
        }
        // Un message perdu en route : je redemande (voir `ASK_EVERY`).
        self.since_talk = (self.since_talk + dt).min(f32::MAX / 2.0);
        for t in self.asked.values_mut().chain(self.answered.values_mut()) {
            *t -= dt;
        }
        self.asked.retain(|p, t| *t > 0.0 && near.contains(p));
        self.answered.retain(|_, t| *t > 0.0);
        if self.since_talk < TALK_RECENT {
            for l in listeners {
                if !self.pubkeys.contains_key(l) {
                    self.missing.insert(*l);
                }
            }
        }
        let mut ask = Vec::new();
        for p in std::mem::take(&mut self.missing) {
            if near.contains(&p) && !self.asked.contains_key(&p) {
                self.asked.insert(p, ASK_EVERY);
                ask.push(p);
            }
        }
        self.send(ask, &VoiceMsg::Ask);
        let hello = self.hello_msg();
        self.send(due, &hello);
        // Quelqu'un ne doit plus m'entendre : nouvelle clé.
        let set: HashSet<u64> = listeners.iter().copied().collect();
        // (Il ne reçoit déjà plus mes messages ; la clé change presque aussitôt en petit
        // groupe, moins souvent dans une foule qui bouge : voir `rekey_gap`.)
        self.rekey_wait -= dt;
        if self.given.iter().any(|g| !set.contains(g)) {
            self.given.retain(|g| set.contains(g));
            self.rekey_due = true;
        }
        if self.rekey_due && self.rekey_wait <= 0.0 {
            self.rekey_due = false;
            self.rekey_wait = rekey_gap(listeners.len());
            self.my_key = voice::new_voice_key();
            self.epoch += 1;
            self.seq = 0;
            self.given.clear();
        }
        for &l in listeners {
            if self.given.contains(&l) {
                continue;
            }
            if let Some(pk) = self.pubkeys.get(&l) {
                let sealed = voice::seal(pk, &self.my_key);
                self.send(
                    vec![l],
                    &VoiceMsg::Key {
                        epoch: self.epoch,
                        sealed,
                    },
                );
                self.given.insert(l);
            }
        }
        // (v476) FPS : mon nœud de voix, à mes coéquipiers.
        self.tend_direct(dt, everyone, listeners);
        // Un autre micro choisi : rouvert au prochain appui (l'ancien se ferme sur son fil).
        let gen = INPUT_GEN.load(Ordering::Relaxed);
        if gen != self.mic_gen {
            self.mic_gen = gen;
            self.mic = None;
            self.mic_failed = false;
            self.resampler = Resampler::default();
        }
        // Micro : ouvert au premier appui, (v473) sur son fil : le jeu ne l'attend pas.
        if ptt && self.mic.is_none() && !self.mic_failed {
            self.mic = Mic::start(self.mic_open);
            self.mic_failed = self.mic.is_none();
            if self.mic_failed {
                log::warn!("aucun micro utilisable (son fil n'a pas pu partir)");
            }
        }
        // (Il n'a pas pu s'ouvrir : plus rien à en attendre jusqu'au choix d'un autre micro.)
        if self.mic.as_ref().is_some_and(Mic::failed) {
            self.mic = None;
            self.mic_failed = true;
        }
        let Some(mic) = &self.mic else {
            self.talking = false;
            self.flush_light();
            return;
        };
        let rate = mic.rate();
        if rate == 0 {
            // (v473) Il s'ouvre encore : rien à envoyer, l'icône dit déjà qu'on parle.
            self.talking = ptt;
            self.pending.clear();
            self.resampler = Resampler::default();
            return;
        }
        let raw = mic.take();
        self.talking = ptt;
        if !ptt {
            self.pending.clear();
            // (v519) La phrase suivante repart de son propre début.
            self.resampler = Resampler::default();
            self.flush_light();
            return;
        }
        let resampled = self.resampler.run(&raw, rate);
        self.pending.extend(resampled);
        let gain = mic_gain();
        while self.pending.len() >= FRAME {
            let frame: Vec<i16> = self
                .pending
                .drain(..FRAME)
                .map(|s| ((s * gain).clamp(-1.0, 1.0) * 32767.0) as i16)
                .collect();
            self.speak(&frame);
        }
    }

    /// Message vocal reçu de `from`, joué au volume `gain` (0 : coupé). `who` : son pseudo
    /// (construction), et si le message est passé par un relais de région (il peut mentir :
    /// un bonjour n'y vaut que signé par la clé du compte de `who`).
    pub fn receive(&mut self, from: u64, who: Option<(&str, bool)>, data: &[u8], gain: f32) {
        let Some(mut msg) = minelib_net::game::decode::<VoiceMsg>(data) else {
            return;
        };
        // Un bonjour arrivé par un relais de région ne vaut que signé par la clé du compte de
        // celui qui le dit (vérifié avec la clé du relais du monde). Par le relais du monde
        // (de confiance, comme en FPS), signé ou non, il compte ; signé, il est vérifié si
        // l'on peut.
        let relayed = who.is_some_and(|w| w.1);
        if let VoiceMsg::Signed { pubkey, .. } = &msg {
            let checked = match (who, self.verify) {
                (Some((who, _)), Some((root, room))) => voice::check_hello(&msg, who, &root, room),
                (_, None) if !relayed => Some(*pubkey),
                _ => None,
            };
            match checked {
                Some(pubkey) => msg = VoiceMsg::Hello { pubkey },
                None => return,
            }
        } else if matches!(msg, VoiceMsg::Hello { .. }) && relayed {
            // Bonjour non signé passé par un relais de région : refusé.
            return;
        }
        match msg {
            VoiceMsg::Hello { pubkey } => match self.pubkeys.insert(from, pubkey) {
                // Nouvelle clé publique : il faudra lui (re)donner ma clé de voix.
                None => {
                    self.given.remove(&from);
                }
                // Changée (son jeu a été relancé) : ma clé publique aussi, tout de suite.
                Some(old) if old != pubkey => {
                    self.given.remove(&from);
                    self.hello.remove(&from);
                }
                Some(_) => {}
            },
            // Il lui manque mon bonjour ou ma clé (perdus en route) : mon bonjour à la
            // prochaine image, ma clé aussi si je parle (au plus une fois par
            // `ANSWER_EVERY` : la demande n'est pas signée, un relais pourrait en inventer).
            VoiceMsg::Ask => {
                if self.answered.contains_key(&from) {
                    return;
                }
                self.answered.insert(from, ANSWER_EVERY);
                self.hello.remove(&from);
                if self.since_talk < TALK_RECENT {
                    self.given.remove(&from);
                }
            }
            // (Déjà vérifié et changé en bonjour plus haut.)
            VoiceMsg::Signed { .. } => {}
            // (v388) Son micro : en main ou non, allumé ou non, son volume.
            VoiceMsg::Mic { held, on, step } => {
                if held {
                    let step = step.min(voice::MIC_STEPS);
                    self.mics.insert(from, (MicState { on, step }, 0.0));
                } else {
                    self.mics.remove(&from);
                }
            }
            VoiceMsg::Key { epoch, sealed } => {
                if let Some(k) = self.id.open(&sealed) {
                    self.theirs.insert(from, (epoch, k));
                }
            }
            VoiceMsg::Frame { epoch, seq, ct } => {
                // (Pas sa clé, ou plus la bonne : je la lui redemande.)
                let Some((e, k)) = self.theirs.get(&from) else {
                    self.missing.insert(from);
                    return;
                };
                if *e != epoch {
                    if epoch > *e {
                        self.missing.insert(from);
                    }
                    return;
                }
                let Some(plain) = voice::decrypt(k, epoch, seq, &ct) else {
                    return;
                };
                self.play(from, voice::decode(&plain, FRAME), gain);
            }
            // (v476) FPS : son nœud de voix (il comprend aussi le son léger).
            VoiceMsg::Node { id } => {
                if let Some(d) = &mut self.direct {
                    d.nodes.insert(from, id);
                }
            }
            VoiceMsg::Light { epoch, seq, ct } => self.play_light(from, epoch, seq, &ct, gain),
        }
    }

    /// (v476) Un paquet léger de `from` : déchiffré, rendu à 16 kHz, joué (un plus vieux que
    /// le dernier joué est jeté).
    fn play_light(&mut self, from: u64, epoch: u32, seq: u32, ct: &[u8], gain: f32) {
        let Some((e, k)) = self.theirs.get(&from) else {
            self.missing.insert(from);
            return;
        };
        if *e != epoch {
            if epoch > *e {
                self.missing.insert(from);
            }
            return;
        }
        if self.light_last.get(&from).is_some_and(|l| *l >= (epoch, seq)) {
            return;
        }
        let Some(plain) = voice::decrypt(k, epoch, seq, ct) else {
            return;
        };
        self.light_last.insert(from, (epoch, seq));
        let pcm = voice::decode_light(&plain);
        if !pcm.is_empty() {
            self.play(from, pcm, gain);
        }
    }

    /// La voix de `from` (16 kHz), jouée au volume `gain`.
    fn play(&mut self, from: u64, pcm: Vec<i16>, gain: f32) {
        self.speaking.insert(from, 0.0);
        let l = loudness(&pcm);
        let e = self.levels.entry(from).or_insert(0.0);
        *e = e.max(l);
        #[cfg(test)]
        {
            self.frames += 1;
            self.heard.insert(from);
        }
        // (v388) Sa voix passe aussi par les haut-parleurs près de lui.
        if self.pa.contains(&from) {
            crate::audio::pa_feed(from, &pcm);
        }
        if gain > 0.0 {
            crate::audio::voice(from, pcm, gain.min(2.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v356) Le niveau d'une voix : rien pour le silence, presque tout pour une voix très
    /// forte, entre les deux pour une voix normale.
    #[test]
    fn le_niveau_d_une_voix() {
        let sine = |amp: f32| -> Vec<i16> {
            (0..960)
                .map(|i| ((i as f32 * 0.06).sin() * amp * 32767.0) as i16)
                .collect()
        };
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[0; 960]), 0.0);
        assert!(loudness(&sine(0.9)) > 0.95, "{}", loudness(&sine(0.9)));
        let normale = loudness(&sine(0.05));
        assert!(normale > 0.3 && normale < 0.8, "{normale}");
        assert!(loudness(&sine(0.001)) < 0.05);
    }

    /// Bonjours envoyés (destinataires de chaque `Hello`).
    fn hellos(rx: &std::sync::mpsc::Receiver<Inbound>) -> Vec<Vec<u64>> {
        let mut out = Vec::new();
        for m in rx.try_iter() {
            if let Inbound::Push(b) | Inbound::Loose(b, _) = m {
                if let Some(Request::Voice { to, data }) = minelib_net::game::decode::<Request>(&b)
                {
                    if matches!(
                        minelib_net::game::decode::<VoiceMsg>(&data),
                        Some(VoiceMsg::Hello { .. })
                    ) {
                        out.push(to);
                    }
                }
            }
        }
        out
    }

    /// Ma clé publique part à chaque nouveau voisin tout de suite, puis toutes les 30 s
    /// seulement (avant : à tous toutes les 3 s), et tout de suite à un voisin dont le jeu
    /// a été relancé.
    #[test]
    fn hellos_go_to_new_neighbours_then_rarely() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut v = Voice::new(tx);
        v.update(0.1, &[1, 2], &[], false);
        assert_eq!(hellos(&rx), vec![vec![1, 2]]);
        for _ in 0..50 {
            v.update(0.1, &[1, 2], &[], false);
        }
        assert!(hellos(&rx).is_empty(), "rien de nouveau en 5 s");
        v.update(0.1, &[1, 2, 3], &[], false);
        assert_eq!(hellos(&rx), vec![vec![3]], "le nouveau seulement");
        let pubkey = Identity::new().public;
        let hello = minelib_net::game::encode(&VoiceMsg::Hello { pubkey });
        v.receive(2, None, &hello, 1.0);
        v.update(0.1, &[1, 2, 3], &[], false);
        assert!(hellos(&rx).is_empty(), "première clé de 2 : rien à redire");
        let relaunched = Identity::new().public;
        let hello = minelib_net::game::encode(&VoiceMsg::Hello { pubkey: relaunched });
        v.receive(2, None, &hello, 1.0);
        v.update(0.1, &[1, 2, 3], &[], false);
        assert_eq!(hellos(&rx), vec![vec![2]], "son jeu a été relancé");
        for _ in 0..300 {
            v.update(0.1, &[1, 2, 3], &[], false);
        }
        let all: usize = hellos(&rx).iter().map(|t| t.len()).sum();
        assert_eq!(all, 3, "chacun une fois en 30 s");
    }

    /// Construction (v137) : les messages perdus en route (un joueur pas encore relié au
    /// relais de région de l'autre) se rattrapent. Bonjours perdus des deux côtés : celui qui
    /// parle demande la clé publique de son auditeur ; clé de voix perdue : l'auditeur reçoit
    /// des paquets illisibles et la redemande.
    #[test]
    fn lost_hellos_and_keys_are_asked_again() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut a = Voice::new(tx.clone());
        let mut b = Voice::new(tx);
        a.route_by_pseudo();
        b.route_by_pseudo();
        let (ka, kb) = (1u64, 2u64);
        // (Achemine ce que `from` a à envoyer vers `to`, ou le perd.)
        fn pass(from: &mut Voice, key: u64, to: &mut Voice, lose: bool) -> usize {
            let out = from.take_out();
            let n = out.len();
            if !lose {
                for (_, d) in out {
                    to.receive(key, None, &d, 0.0);
                }
            }
            n
        }
        // Les deux bonjours se perdent.
        a.update(0.1, &[kb], &[kb], false);
        b.update(0.1, &[ka], &[ka], false);
        pass(&mut a, ka, &mut b, true);
        pass(&mut b, kb, &mut a, true);
        // A parle : il n'a pas la clé publique de B, il la lui demande ; B redonne son
        // bonjour ; A lui donne sa clé de voix, mais elle se perd.
        a.talk_once();
        a.update(0.1, &[kb], &[kb], false);
        assert!(pass(&mut a, ka, &mut b, false) > 0, "demande de A");
        b.update(0.1, &[ka], &[ka], false);
        pass(&mut b, kb, &mut a, false);
        assert_eq!(a.known().0, 1, "A a la clé publique de B");
        a.update(0.1, &[kb], &[kb], false);
        pass(&mut a, ka, &mut b, true);
        // A parle encore : B reçoit des paquets illisibles et redemande la clé ; A la redonne.
        a.talk_once();
        pass(&mut a, ka, &mut b, false);
        assert_eq!(b.frames, 0);
        b.update(0.1, &[ka], &[ka], false);
        pass(&mut b, kb, &mut a, false);
        a.update(0.1, &[kb], &[kb], false);
        pass(&mut a, ka, &mut b, false);
        a.talk_once();
        pass(&mut a, ka, &mut b, false);
        assert_eq!(b.frames, 1, "B entend A");
        // Une demande par `ASK_EVERY` au plus, une réponse par `ANSWER_EVERY` au plus.
        for _ in 0..5 {
            b.receive(ka, None, &minelib_net::game::encode(&VoiceMsg::Ask), 0.0);
        }
        b.update(0.1, &[ka], &[ka], false);
        let answers = b.take_out();
        assert_eq!(answers.len(), 1, "un seul bonjour en réponse");
    }

    /// Construction (v137) : un bonjour arrivé par un relais de région ne vaut que signé par
    /// la clé du compte de celui qui le dit (certificat du relais du monde) ; un relais qui
    /// mettrait sa propre clé, ou attribuerait le bonjour d'un joueur à un autre, est ignoré.
    #[test]
    fn hellos_through_a_region_relay_must_be_signed_by_the_account() {
        use minelib_net::ed25519_dalek::SigningKey;
        let root = SigningKey::from_bytes(&[3; 32]);
        let room = 42;
        let account = |name: &str, seed: u8| {
            let key = SigningKey::from_bytes(&[seed; 32]);
            let cert = minelib_net::sovereign::Cert::issue(
                &root,
                room,
                name,
                key.verifying_key().to_bytes(),
                u64::MAX / 2,
            );
            Signer { key, cert, room }
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut alice = Voice::new(tx.clone());
        alice.route_by_pseudo();
        alice.set_signer(account("Alice", 1));
        alice.set_verify(root.verifying_key().to_bytes(), room);
        let mut bob = Voice::new(tx);
        bob.route_by_pseudo();
        bob.set_signer(account("Bob", 2));
        bob.set_verify(root.verifying_key().to_bytes(), room);
        let (ka, kb) = (key_of("Alice"), key_of("Bob"));
        alice.update(0.1, &[kb], &[kb], false);
        let out = alice.take_out();
        assert_eq!(out.len(), 1);
        let hello = &out[0].1;
        // Attribué à un autre par le relais : ignoré.
        bob.receive(key_of("Carol"), Some(("Carol", true)), hello, 1.0);
        assert!(!bob.pubkeys.contains_key(&key_of("Carol")));
        // Le vrai : accepté.
        bob.receive(ka, Some(("Alice", true)), hello, 1.0);
        assert!(bob.pubkeys.contains_key(&ka));
        // Un relais qui met sa propre clé publique dans un bonjour non signé : refusé ;
        // le même par le relais du monde (de confiance, comme en FPS) : accepté.
        let fake = minelib_net::game::encode(&VoiceMsg::Hello {
            pubkey: Identity::new().public,
        });
        let before = bob.pubkeys[&ka];
        bob.receive(ka, Some(("Alice", true)), &fake, 1.0);
        assert_eq!(bob.pubkeys[&ka], before, "par un relais de région : refusé");
        bob.receive(ka, Some(("Alice", false)), &fake, 1.0);
        assert_ne!(bob.pubkeys[&ka], before, "par le relais du monde : accepté");
        // Signé par une autre clé que celle du certificat (relais qui garde le certificat
        // d'Alice et signe lui-même sa clé) : refusé.
        let liar = SigningKey::from_bytes(&[9; 32]);
        let forged = match minelib_net::game::decode::<VoiceMsg>(hello) {
            Some(VoiceMsg::Signed { cert, .. }) => {
                minelib_net::voice::signed_hello(&liar, cert, room, Identity::new().public)
            }
            _ => unreachable!(),
        };
        let now = bob.pubkeys[&ka];
        bob.receive(
            ka,
            Some(("Alice", true)),
            &minelib_net::game::encode(&forged),
            1.0,
        );
        assert_eq!(bob.pubkeys[&ka], now);
    }

    /// (v476) FPS : la voix de A va de joueur à joueur à B (qui a un nœud de voix), en son
    /// léger, sans rien par le relais ; à C (un jeu d'avant) comme avant, par le relais. Le nœud
    /// de A n'est dit qu'à ses coéquipiers. Le lien de B tombe : son léger par le relais. Le
    /// micro lâché : le son en attente part.
    #[test]
    fn teammates_hear_each_other_from_player_to_player_in_the_light_sound() {
        let net = minelib_p2p::LocalNet::new();
        let mut voices: Vec<(u64, Voice, std::sync::mpsc::Receiver<Inbound>)> = (1..=3u64)
            .map(|id| {
                let (tx, rx) = std::sync::mpsc::channel();
                (id, Voice::new(tx), rx)
            })
            .collect();
        voices[0].1.direct_voice_local(&net);
        voices[1].1.direct_voice_local(&net);
        // 1, 2 et 3 sont coéquipiers ; 4, un adversaire.
        let everyone = |id: u64| -> Vec<u64> { (1..=4u64).filter(|i| *i != id).collect() };
        let mates = |id: u64| -> Vec<u64> { (1..=3u64).filter(|i| *i != id).collect() };
        // Une image pour chacun, puis le relais : (destinataire, ce qu'il reçoit), et le compte
        // de ce qui est passé par lui (Light, Frame, Node vers 4).
        let mut relayed = (0usize, 0usize, 0usize);
        let frame = |voices: &mut Vec<(u64, Voice, std::sync::mpsc::Receiver<Inbound>)>,
                         relayed: &mut (usize, usize, usize)| {
            let mut out: Vec<(u64, u64, Vec<u8>)> = Vec::new();
            for (id, v, rx) in voices.iter_mut() {
                v.update(0.05, &everyone(*id), &mates(*id), false);
                for m in rx.try_iter() {
                    let (Inbound::Push(b) | Inbound::Loose(b, _)) = m else { continue };
                    if let Some(Request::Voice { to, data }) = minelib_net::game::decode::<Request>(&b) {
                        for t in to {
                            out.push((*id, t, data.clone()));
                        }
                    }
                }
            }
            for (from, to, data) in out {
                match minelib_net::game::decode::<VoiceMsg>(&data) {
                    Some(VoiceMsg::Light { .. }) => relayed.0 += 1,
                    Some(VoiceMsg::Frame { .. }) => relayed.1 += 1,
                    Some(VoiceMsg::Node { .. }) if to == 4 => relayed.2 += 1,
                    _ => {}
                }
                if let Some((_, v, _)) = voices.iter_mut().find(|x| x.0 == to) {
                    v.receive(from, None, &data, 0.0);
                }
            }
            for (_, v, _) in voices.iter_mut() {
                for (from, data) in v.take_direct() {
                    v.receive_direct(from, &data, 0.0);
                }
            }
        };
        let linked = |v: &Voice| -> usize {
            v.direct.as_ref().and_then(|d| d.node.lock().unwrap().as_ref().map(|n| n.linked().len())).unwrap_or(0)
        };
        let t = std::time::Instant::now();
        while linked(&voices[0].1) < 1 || linked(&voices[1].1) < 1 || voices[0].1.given.len() < 2 {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "A et B ne se lient pas");
            frame(&mut voices, &mut relayed);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(relayed.2, 0, "mon nœud n'est dit qu'à mes coéquipiers");
        // A parle 200 ms : 5 paquets légers à B de joueur à joueur, 10 comme avant à C par le
        // relais, aucun paquet léger par le relais.
        let voice: Vec<i16> = (0..FRAME).map(|i| ((i as f32 * 0.17).sin() * 6000.0) as i16).collect();
        relayed = (0, 0, 0);
        for _ in 0..10 {
            voices[0].1.speak(&voice);
        }
        let t = std::time::Instant::now();
        while voices[1].1.frames < 5 || voices[2].1.frames < 10 {
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "{} / {}", voices[1].1.frames, voices[2].1.frames);
            frame(&mut voices, &mut relayed);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!((voices[1].1.frames, voices[1].1.direct_frames), (5, 5));
        assert_eq!(voices[2].1.frames, 10);
        assert_eq!(relayed.0, 0, "rien en son léger par le relais");
        assert_eq!(relayed.1, 10, "à C, comme avant");
        assert!(voices[1].1.levels.get(&1).is_some_and(|l| *l > 0.0), "B entend A");
        // Le nœud de B s'en va : A envoie son son léger à B par le relais.
        drop(voices[1].1.direct.as_ref().unwrap().node.lock().unwrap().take());
        let t = std::time::Instant::now();
        while linked(&voices[0].1) > 0 {
            assert!(t.elapsed() < std::time::Duration::from_secs(20), "le lien ne tombe pas");
            frame(&mut voices, &mut relayed);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        relayed = (0, 0, 0);
        for _ in 0..2 {
            voices[0].1.speak(&voice);
        }
        frame(&mut voices, &mut relayed);
        assert_eq!(relayed.0, 1, "un paquet léger par le relais");
        assert_eq!(voices[1].1.frames, 6);
        // Le micro lâché après 20 ms : le son en attente part, complété de silence.
        voices[0].1.speak(&voice);
        voices[0].1.flush_light();
        relayed = (0, 0, 0);
        frame(&mut voices, &mut relayed);
        assert_eq!(relayed.0, 1);
        assert_eq!(voices[1].1.frames, 7);
    }

    #[test]
    fn resampling_48k_gives_16k() {
        let input = vec![0.5f32; 4800];
        let out = Resampler::default().run(&input, 48_000);
        assert!((out.len() as i32 - 1600).abs() <= 1, "{}", out.len());
    }

    /// (v519) Le micro rend ce qu'il a reçu en morceaux de toutes tailles (souvent petits, une
    /// image du jeu à 300 images par seconde) : la voix rééchantillonnée morceau par morceau est
    /// celle d'un seul tenant, sans un échantillon de moins (avant : un de perdu par morceau,
    /// la voix un peu trop rapide).
    #[test]
    fn la_voix_du_micro_garde_sa_vitesse_morceau_par_morceau() {
        for from in [48_000u32, 44_100, 32_000, 24_000, 8_000] {
            let n = from as usize * 2;
            let input: Vec<f32> = (0..n)
                .map(|i| (i as f32 * 440.0 / from as f32 * std::f32::consts::TAU).sin() * 0.5)
                .collect();
            let whole = Resampler::default().run(&input, from);
            let mut r = Resampler::default();
            let mut pieces = Vec::new();
            let mut at = 0;
            let mut k = 0usize;
            while at < n {
                // Des morceaux de 1 à 211 échantillons.
                let len = (1 + (k * 37) % 211).min(n - at);
                pieces.extend(r.run(&input[at..at + len], from));
                at += len;
                k += 1;
            }
            assert_eq!(pieces.len(), whole.len(), "{from} Hz : {} morceaux", k);
            let worst = pieces
                .iter()
                .zip(&whole)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{from} Hz : écart {worst}");
            // Deux secondes donnent deux secondes à 16 kHz (au dernier échantillon reçu près,
            // qui attend le suivant).
            let slack = 1 + (RATE / from) as i64;
            assert!(
                (whole.len() as i64 - 32_000).abs() <= slack,
                "{from} Hz : {}",
                whole.len()
            );
        }
    }

    /// (v473) Paquets de voix envoyés.
    fn frames(rx: &std::sync::mpsc::Receiver<Inbound>) -> usize {
        rx.try_iter()
            .filter_map(|m| match m {
                Inbound::Push(b) | Inbound::Loose(b, _) => minelib_net::game::decode::<Request>(&b),
                _ => None,
            })
            .filter(|r| match r {
                Request::Voice { data, .. } => matches!(
                    minelib_net::game::decode::<VoiceMsg>(data),
                    Some(VoiceMsg::Frame { .. })
                ),
                _ => false,
            })
            .count()
    }

    /// (v473) Attend `done` 20 s au plus.
    fn wait_for(mut done: impl FnMut() -> bool) -> bool {
        let t = std::time::Instant::now();
        while !done() && t.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        done()
    }

    /// (v473) Un micro lent à s'ouvrir (un casque Bluetooth qui passe en mains libres : 352 ms
    /// chez Viendax, l'image figée d'autant) : le jeu ne l'attend pas. Tant qu'il s'ouvre, rien
    /// ne part et l'icône dit déjà qu'on parle ; ouvert, la voix part.
    #[test]
    fn le_jeu_n_attend_pas_un_micro_lent_a_s_ouvrir() {
        static PORTE: AtomicBool = AtomicBool::new(false);
        static OUVERT: AtomicBool = AtomicBool::new(false);
        fn lent(shared: &Arc<MicShared>) -> Option<(Box<dyn std::any::Any>, u32)> {
            wait_for(|| PORTE.load(Ordering::Acquire));
            // Ce qu'il a déjà entendu en s'ouvrant (0,1 s à 48 kHz).
            shared
                .buf
                .lock()
                .unwrap()
                .extend(std::iter::repeat_n(0.1, 4_800));
            OUVERT.store(true, Ordering::Release);
            Some((Box::new(()), 48_000))
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mut v = Voice::new(tx);
        v.mic_open = lent;
        // Un auditeur : sa clé publique, puis ma clé de voix pour lui.
        let pubkey = Identity::new().public;
        v.receive(
            7,
            None,
            &minelib_net::game::encode(&VoiceMsg::Hello { pubkey }),
            1.0,
        );
        v.update(0.01, &[7], &[7], false);
        assert!(v.given.contains(&7));
        // Premier appui : le micro s'ouvre à part, le jeu continue.
        v.update(0.01, &[7], &[7], true);
        assert!(
            !OUVERT.load(Ordering::Acquire),
            "le jeu a attendu l'ouverture du micro"
        );
        assert!(v.talking, "l'icône dit qu'on parle pendant l'ouverture");
        for _ in 0..5 {
            v.update(0.01, &[7], &[7], true);
        }
        assert!(!OUVERT.load(Ordering::Acquire));
        assert_eq!(frames(&rx), 0, "rien ne part avant l'ouverture");
        // Ouvert : la voix part, ce qu'il a entendu en s'ouvrant compris.
        PORTE.store(true, Ordering::Release);
        let mut sent = 0;
        assert!(wait_for(|| {
            v.update(0.01, &[7], &[7], true);
            sent += frames(&rx);
            sent >= 5
        }));
        assert!(v.talking);
        // Touche lâchée : plus rien ne part.
        v.update(0.01, &[7], &[7], false);
        v.mic
            .as_ref()
            .unwrap()
            .shared
            .buf
            .lock()
            .unwrap()
            .extend([0.1; 4_800]);
        v.update(0.01, &[7], &[7], false);
        assert_eq!(frames(&rx), 0);
        assert!(!v.talking);
    }

    /// (v473) Fermer le micro (la partie quittée, un autre micro choisi) ne fait pas attendre
    /// le jeu non plus : le flux se ferme sur le fil du micro.
    #[test]
    fn le_jeu_n_attend_pas_la_fermeture_du_micro() {
        static PORTE: AtomicBool = AtomicBool::new(false);
        static FERME: AtomicBool = AtomicBool::new(false);
        struct Flux;
        impl Drop for Flux {
            fn drop(&mut self) {
                wait_for(|| PORTE.load(Ordering::Acquire));
                FERME.store(true, Ordering::Release);
            }
        }
        fn ouvre(_: &Arc<MicShared>) -> Option<(Box<dyn std::any::Any>, u32)> {
            Some((Box::new(Flux), 48_000))
        }
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut v = Voice::new(tx);
        v.mic_open = ouvre;
        v.update(0.01, &[], &[], true);
        let ouvert = |v: &Voice| v.mic.as_ref().is_some_and(|m| m.rate() == 48_000);
        assert!(wait_for(|| ouvert(&v)));
        drop(v);
        assert!(
            !FERME.load(Ordering::Acquire),
            "le jeu a attendu la fermeture du micro"
        );
        PORTE.store(true, Ordering::Release);
        assert!(
            wait_for(|| FERME.load(Ordering::Acquire)),
            "le flux est fermé, sur le fil du micro"
        );
    }

    /// (v473) Un micro qui ne s'ouvre pas : l'icône le dit (« Aucun micro ») et il n'est pas
    /// réessayé à chaque image.
    #[test]
    fn un_micro_qui_ne_s_ouvre_pas() {
        static ESSAIS: AtomicU32 = AtomicU32::new(0);
        fn aucun(_: &Arc<MicShared>) -> Option<(Box<dyn std::any::Any>, u32)> {
            ESSAIS.fetch_add(1, Ordering::Relaxed);
            None
        }
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut v = Voice::new(tx);
        v.mic_open = aucun;
        assert!(wait_for(|| {
            v.update(0.01, &[], &[], true);
            v.mic_failed
        }));
        for _ in 0..10 {
            v.update(0.01, &[], &[], true);
        }
        assert!(!v.talking, "l'icône dit « Aucun micro »");
        // (Pas réessayé à chaque image.)
        assert_eq!(ESSAIS.load(Ordering::Relaxed), 1);
    }
}
