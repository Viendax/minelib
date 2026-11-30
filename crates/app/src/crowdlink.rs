//! (v435) PNJ connectés (`/npc reseau`) : les premiers PNJ de notre foule d'essai passent par
//! le relais du monde comme de vrais joueurs.
//!
//! La foule d'essai montre ce que coûtent des milliers de joueurs à l'image ; ici, ce qu'en
//! coûterait le réseau. Chaque PNJ connecté fait ce que ferait son jeu : une position par image
//! au plus (ses images par seconde à lui), à la cadence de `buildnet::pos_every` selon les
//! joueurs autour de lui, et dans une foule des positions rapprochées entre deux. Elles passent
//! par une ligne imitée : un retard, une gigue, des pertes. Comme sur TCP ou QUIC, une position
//! perdue n'est pas sautée : elle repart après environ un aller-retour, et celles qui la
//! suivent l'attendent (elles arrivent ensuite d'un coup). Le relais du monde les reçoit
//! regroupées (`BuildMsg::CrowdLink`) et les traite une à une comme celles de vrais joueurs
//! (`minelib_relay::pnj`, qui dit au journal ce qu'il en coûterait au PC qui le tient). Elles
//! nous reviennent comme d'autres joueurs (lissage, liste des joueurs, pseudo « PNJ 12 ») : ces
//! PNJ ne sont plus dessinés ici comme ceux de la foule (`Npc::linked`). Les autres joueurs,
//! eux, les voient toujours par les paquets de la foule : rien de ces essais ne sort du PC.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use glam::Vec3;

use crate::crowd::Crowd;

/// Le plus de PNJ connectés (ce que le relais accepte).
pub const MAX: usize = minelib_net::game::CROWD_LINK_MAX;
/// Bornes des réglages de la ligne : retard et gigue (s), pertes (part des positions).
const DELAY_MAX: f32 = 1.0;
const JITTER_MAX: f32 = 1.0;
const LOSS_MAX: f32 = 0.5;
/// Images par seconde possibles d'un jeu de PNJ.
const FPS_MIN: f32 = 10.0;
const FPS_MAX: f32 = 1000.0;
/// Sans réglage : chaque PNJ a 60, 144 ou 240 images par seconde (comme une foule de vrais
/// joueurs, du PC portable au PC de jeu).
const FPS_MIX: [f32; 3] = [60.0, 144.0, 240.0];
/// Un `CrowdLink` part au plus toutes les… (s) : le relais en prend 300 par seconde.
const SEND_EVERY: f32 = 1.0 / 256.0;
/// Positions par paquet (chaque sorte), au plus.
const PER_MESSAGE: usize = 1024;
/// Le jeu de l'OP a pris du retard (image lente) : les PNJ n'en rattrapent que ça (s). Leurs
/// vrais jeux, eux, n'auraient pas attendu ; rejouer tout le retard d'un coup ferait une
/// rafale qu'aucun vrai joueur n'envoie.
const CATCH_UP: f32 = 0.05;
/// Voisins d'un PNJ comptés à cette distance (chunks) : ceux dont un vrai jeu recevrait les
/// positions (`zones::NEAR` du relais).
const NEAR_CHUNKS: i32 = 12;
/// Voisins recomptés toutes les… (s).
const RECOUNT_S: f32 = 1.0;
/// Une ligne au journal toutes les… (s).
const LOG_EVERY: f32 = 10.0;
/// Positions en attente dans les lignes, au plus (au-delà, les plus récentes attendent leur
/// tour : rien n'est perdu sans le dire).
const QUEUE_MAX: usize = 1 << 18;
/// Rien de nos PNJ connectés ne nous est revenu depuis ce temps (s) : le relais ne les prend
/// pas (relais d'avant la v435, ou pas celui du monde).
const UNANSWERED_S: f32 = 8.0;

/// Réglages de `/npc reseau`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// PNJ connectés (les premiers de la foule, sans le personnage caché).
    pub count: usize,
    /// Retard d'un trajet (s), gigue (s : de 0 à elle en plus, au hasard), pertes (part des
    /// positions).
    pub delay: f32,
    pub jitter: f32,
    pub loss: f32,
    /// Images par seconde des jeux des PNJ (rien : `FPS_MIX`).
    pub fps: Option<f32>,
}

impl Settings {
    /// Ce que dit la commande : un nombre, puis des réglages (`pertes=2`, `retard=40`,
    /// `gigue=30`, `ips=144`, ou `mediocre` : 2 % de pertes, 40 ms de retard, 30 ms de gigue ;
    /// `mauvaise` : 5 %, 120 ms, 80 ms). Les pertes en %, le retard et la gigue en ms.
    pub fn parse(words: &[&str]) -> Result<Settings, String> {
        let mut it = words.iter();
        let count = it
            .next()
            .and_then(|w| w.parse::<usize>().ok())
            .filter(|n| (1..=MAX).contains(n))
            .ok_or_else(|| format!("un nombre de PNJ de 1 à {MAX}"))?;
        let mut s = Settings {
            count,
            delay: 0.0,
            jitter: 0.0,
            loss: 0.0,
            fps: None,
        };
        for w in it {
            let w = w.to_lowercase();
            match w.as_str() {
                "mediocre" | "médiocre" => {
                    (s.loss, s.delay, s.jitter) = (0.02, 0.040, 0.030);
                    continue;
                }
                "mauvaise" | "mauvais" => {
                    (s.loss, s.delay, s.jitter) = (0.05, 0.120, 0.080);
                    continue;
                }
                _ => {}
            }
            let Some((key, value)) = w.split_once('=') else {
                return Err(format!("« {w} » : réglage inconnu"));
            };
            let num = value
                .trim_end_matches("ms")
                .trim_end_matches('%')
                .replace(',', ".")
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .ok_or_else(|| format!("« {w} » : un nombre est attendu"))?;
            match key {
                "pertes" | "perte" => s.loss = (num / 100.0).min(LOSS_MAX),
                "retard" | "latence" => s.delay = (num / 1000.0).min(DELAY_MAX),
                "gigue" => s.jitter = (num / 1000.0).min(JITTER_MAX),
                "ips" | "images" | "fps" => s.fps = Some(num.clamp(FPS_MIN, FPS_MAX)),
                _ => return Err(format!("« {key} » : réglage inconnu")),
            }
        }
        Ok(s)
    }

    /// La ligne imitée, en clair.
    pub fn line_text(&self) -> String {
        let fps = match self.fps {
            Some(f) => format!("{f:.0} images par seconde"),
            None => "60, 144 ou 240 images par seconde".into(),
        };
        if self.delay == 0.0 && self.jitter == 0.0 && self.loss == 0.0 {
            format!("ligne parfaite, {fps}")
        } else {
            format!(
                "retard {:.0} ms, gigue {:.0} ms, pertes {:.1} %, {fps}",
                self.delay * 1000.0,
                self.jitter * 1000.0,
                self.loss * 100.0
            )
        }
    }
}

/// Une position d'un PNJ connecté, à envoyer (place dans la partie, pas encore absolue).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sent {
    /// Son numéro de PNJ connecté (0 à `MAX`), pas sa place dans la foule.
    pub npc: u16,
    pub pos: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub speed: f32,
    /// L'aller-retour de sa ligne (ms), comme le ping d'un vrai joueur.
    pub ping: u16,
}

/// Ce qui part dans un `CrowdLink` : les positions pour tous, et les rapprochées.
pub type Message = (Vec<Sent>, Vec<Sent>);

/// Un PNJ connecté : ce que ferait son jeu.
struct Bot {
    /// Sa place dans la foule.
    index: usize,
    /// Une image de son jeu (s), et le temps passé vers la prochaine.
    frame: f32,
    acc: f32,
    pos_timer: f32,
    close_timer: f32,
    /// Joueurs autour de lui (ce que son jeu compterait).
    others: usize,
    /// Sa ligne : l'heure (µs) à laquelle elle aura rendu tout ce qui lui a été confié (elle
    /// rend dans l'ordre).
    free_at: u64,
}

/// Une position confiée à une ligne, rendue à l'heure `at` (µs).
struct Due {
    at: u64,
    seq: u64,
    close: bool,
    sent: Sent,
}

impl PartialEq for Due {
    fn eq(&self, o: &Self) -> bool {
        (self.at, self.seq) == (o.at, o.seq)
    }
}
impl Eq for Due {}
impl PartialOrd for Due {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Due {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (self.at, self.seq).cmp(&(o.at, o.seq))
    }
}

/// Ce qui est compté depuis la dernière ligne du journal.
#[derive(Default)]
struct Counts {
    normal: u64,
    close: u64,
    lost: u64,
    messages: u64,
    /// Attente dans la ligne : totale (µs) et la plus longue.
    waited: u64,
    waited_max: u64,
    delivered: u64,
    /// Reçus du relais : positions de PNJ connectés, octets de positions (tous les joueurs).
    heard_bots: u64,
    heard_bytes: u64,
}

pub struct Link {
    pub settings: Settings,
    bots: Vec<Bot>,
    queue: BinaryHeap<Reverse<Due>>,
    /// Horloge des lignes (µs).
    clock: u64,
    seq: u64,
    seed: u32,
    send_wait: f32,
    recount: f32,
    log_in: f32,
    counts: Counts,
    /// Prêtes à partir (rendues par leur ligne) : pour tous, rapprochées.
    out: Message,
    /// Depuis quand des PNJ sont connectés (s), et ce qui nous en est revenu en tout.
    age: f32,
    heard_total: u64,
}

impl Link {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            bots: Vec::new(),
            queue: BinaryHeap::new(),
            clock: 0,
            seq: 0,
            seed: 0x2545_f491,
            send_wait: 0.0,
            recount: 0.0,
            log_in: LOG_EVERY,
            counts: Counts::default(),
            out: (Vec::new(), Vec::new()),
            age: 0.0,
            heard_total: 0,
        }
    }

    /// Des PNJ sont connectés depuis `UNANSWERED_S` et rien d'eux ne nous est revenu : le
    /// relais ne les prend pas.
    pub fn unanswered(&self) -> bool {
        self.age >= UNANSWERED_S && self.heard_total == 0
    }

    /// PNJ connectés en ce moment.
    pub fn linked(&self) -> usize {
        self.bots.len()
    }

    /// Ce qu'on vient de recevoir du relais (`BuildNet::take_heard`) : positions de PNJ
    /// connectés, octets de positions (tous les joueurs) ; dit avec la ligne du journal.
    pub fn heard(&mut self, (bots, bytes): (u64, u64)) {
        self.counts.heard_bots += bots;
        self.counts.heard_bytes += bytes;
        self.heard_total += bots;
    }

    fn rnd(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Nouveaux réglages (le même lien continue : ses PNJ gardent leurs lignes).
    pub fn set(&mut self, crowd: &mut Crowd, settings: Settings) {
        self.settings = settings;
        self.relink(crowd);
    }

    /// Ses PNJ redeviennent des PNJ de la foule.
    pub fn release(&mut self, crowd: &mut Crowd) {
        for b in self.bots.drain(..) {
            if let Some(n) = crowd.npcs.get_mut(b.index) {
                n.linked = false;
            }
        }
        self.queue.clear();
        self.out = (Vec::new(), Vec::new());
    }

    /// Les PNJ connectés : les `count` premiers de la foule (sans le personnage caché), à
    /// mesure qu'elle se remplit.
    fn relink(&mut self, crowd: &mut Crowd) {
        let want = self.settings.count.min(MAX);
        while self.bots.len() > want {
            if let Some(b) = self.bots.pop() {
                if let Some(n) = crowd.npcs.get_mut(b.index) {
                    n.linked = false;
                }
            }
        }
        if self.bots.len() >= want {
            return;
        }
        let mut next = self.bots.last().map_or(0, |b| b.index + 1);
        while self.bots.len() < want && next < crowd.npcs.len() {
            let i = next;
            next += 1;
            if crowd.npcs[i].hidden {
                continue;
            }
            crowd.npcs[i].linked = true;
            let k = self.bots.len();
            let fps = self.settings.fps.unwrap_or(FPS_MIX[k % FPS_MIX.len()]);
            let start = self.rnd();
            self.bots.push(Bot {
                index: i,
                frame: 1.0 / fps,
                acc: start / fps,
                pos_timer: start * 0.1,
                close_timer: 0.0,
                others: 1,
                free_at: self.clock,
            });
        }
    }

    /// Les joueurs autour de chaque PNJ : les autres PNJ connectés et nous, à
    /// `NEAR_CHUNKS` chunks au plus.
    fn count_others(&mut self, crowd: &Crowd, me: Vec3) {
        let chunk = |p: Vec3| ((p.x / 16.0).floor() as i32, (p.z / 16.0).floor() as i32);
        let at: Vec<(i32, i32)> = self
            .bots
            .iter()
            .map(|b| {
                crowd
                    .npcs
                    .get(b.index)
                    .map_or((i32::MAX / 2, 0), |n| chunk(n.pos))
            })
            .collect();
        let mine = chunk(me);
        let near = |a: (i32, i32), b: (i32, i32)| {
            (a.0 - b.0).abs() <= NEAR_CHUNKS && (a.1 - b.1).abs() <= NEAR_CHUNKS
        };
        for (k, b) in self.bots.iter_mut().enumerate() {
            let a = at[k];
            let bots = at.iter().filter(|&&c| near(a, c)).count().saturating_sub(1);
            b.others = bots + near(a, mine) as usize;
        }
    }

    /// Une image du jeu : chaque PNJ connecté fait les siennes (positions confiées à sa
    /// ligne) ; ce que les lignes rendent part au relais, en messages (`SEND_EVERY` au plus
    /// souvent). `me` : nos pieds.
    pub fn update(&mut self, crowd: &mut Crowd, me: Vec3, dt: f32) -> Vec<Message> {
        self.relink(crowd);
        let dt = dt.clamp(0.0, 1.0);
        if !self.bots.is_empty() {
            self.age += dt;
        }
        self.clock += (dt as f64 * 1e6) as u64;
        self.recount -= dt;
        if self.recount <= 0.0 {
            self.recount = RECOUNT_S;
            self.count_others(crowd, me);
        }
        let s = self.settings;
        let ping = (2.0 * s.delay * 1000.0 + s.jitter * 500.0).round().max(1.0) as u16;
        let fastest = crate::buildnet::POS_FASTEST;
        let close_from = crate::buildnet::POS_CLOSE;
        for k in 0..self.bots.len() {
            let (index, frame) = (self.bots[k].index, self.bots[k].frame);
            let Some(n) = crowd.npcs.get(index) else {
                continue;
            };
            let sent = Sent {
                npc: k as u16,
                pos: n.pos,
                yaw: n.yaw,
                pitch: n.pitch,
                speed: n.ground_speed(),
                ping,
            };
            self.bots[k].acc = (self.bots[k].acc + dt).min(CATCH_UP.max(frame));
            while self.bots[k].acc >= frame {
                let b = &mut self.bots[k];
                b.acc -= frame;
                b.pos_timer -= frame;
                b.close_timer -= frame;
                let close = if b.pos_timer <= 0.0 && b.close_timer <= 0.0 {
                    let every = crate::buildnet::pos_every(b.others, false).max(fastest);
                    b.pos_timer = (b.pos_timer + every).max(0.0);
                    b.close_timer = (b.close_timer + fastest).max(0.0);
                    false
                } else if b.close_timer <= 0.0 && b.others > close_from {
                    b.close_timer = (b.close_timer + fastest).max(0.0);
                    true
                } else {
                    continue;
                };
                self.confide(k, close, sent);
            }
        }
        // Ce que les lignes rendent maintenant.
        while self.queue.peek().is_some_and(|d| d.0.at <= self.clock) {
            let Some(Reverse(d)) = self.queue.pop() else {
                break;
            };
            self.counts.delivered += 1;
            if d.close {
                self.out.1.push(d.sent);
            } else {
                self.out.0.push(d.sent);
            }
        }
        self.send_wait -= dt;
        let mut messages = Vec::new();
        if self.send_wait <= 0.0 && !(self.out.0.is_empty() && self.out.1.is_empty()) {
            self.send_wait = (self.send_wait + SEND_EVERY).max(0.0);
            // (Après une rafale, plusieurs messages : chacun de taille raisonnable.)
            while !(self.out.0.is_empty() && self.out.1.is_empty()) {
                let a = self.out.0.len().min(PER_MESSAGE);
                let b = self.out.1.len().min(PER_MESSAGE);
                messages.push((
                    self.out.0.drain(..a).collect(),
                    self.out.1.drain(..b).collect(),
                ));
                self.counts.messages += 1;
            }
        }
        self.log_in -= dt;
        if self.log_in <= 0.0 {
            self.log_in = LOG_EVERY;
            self.log();
        }
        messages
    }

    /// Le PNJ `k` envoie `sent` : confiée à sa ligne, rendue plus tard (retard, gigue ;
    /// perdue : renvoyée après environ un aller-retour, et les suivantes l'attendent).
    fn confide(&mut self, k: usize, close: bool, sent: Sent) {
        let s = self.settings;
        let mut delay = s.delay + self.rnd() * s.jitter;
        if s.loss > 0.0 && self.rnd() < s.loss {
            delay += 2.0 * s.delay.max(0.010) + 0.010;
            self.counts.lost += 1;
        }
        let at = (self.clock + (delay as f64 * 1e6) as u64).max(self.bots[k].free_at);
        self.bots[k].free_at = at;
        let waited = at - self.clock;
        self.counts.waited += waited;
        self.counts.waited_max = self.counts.waited_max.max(waited);
        if close {
            self.counts.close += 1;
        } else {
            self.counts.normal += 1;
        }
        if self.queue.len() >= QUEUE_MAX {
            return;
        }
        self.seq += 1;
        self.queue.push(Reverse(Due {
            at,
            seq: self.seq,
            close,
            sent,
        }));
    }

    fn log(&mut self) {
        let c = std::mem::take(&mut self.counts);
        let s = LOG_EVERY as f64;
        let made = c.normal + c.close;
        log::info!(
            "PNJ connectés (jeu, {s:.0} s) : {} PNJ ({}) ; {:.0} positions envoyées par seconde \
             (dont {:.0} rapprochées), {:.0} perdues et renvoyées ; {:.0} messages par seconde \
             au relais ; attente dans la ligne {:.0} ms en moyenne, {:.0} au plus ; {} en \
             attente ; reçu du relais : {:.0} positions de PNJ par seconde, {:.0} kbit/s de \
             positions en tout",
            self.bots.len(),
            self.settings.line_text(),
            made as f64 / s,
            c.close as f64 / s,
            c.lost as f64 / s,
            c.messages as f64 / s,
            c.waited as f64 / made.max(1) as f64 / 1000.0,
            c.waited_max as f64 / 1000.0,
            self.queue.len(),
            c.heard_bots as f64 / s,
            c.heard_bytes as f64 * 8.0 / 1000.0 / s,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(count: usize) -> Settings {
        Settings {
            count,
            delay: 0.0,
            jitter: 0.0,
            loss: 0.0,
            fps: Some(240.0),
        }
    }

    /// Une ligne parfaite : chaque PNJ envoie ce qu'enverrait son jeu à 240 images par seconde
    /// dans une foule de 20 (48 positions pour tous par seconde, les rapprochées entre deux :
    /// une par image en tout), sous la limite du relais.
    #[test]
    fn each_npc_sends_what_its_game_would() {
        let at: Vec<Vec3> = (0..20)
            .map(|k| Vec3::new((k % 5) as f32 * 2.0, 11.0, (k / 5) as f32 * 2.0))
            .collect();
        let mut crowd = Crowd::standing(&at);
        let mut link = Link::new(settings(20));
        let (mut normal, mut close) = (vec![0u32; 20], vec![0u32; 20]);
        let mut messages = 0;
        for _ in 0..400 {
            for (n, c) in link.update(&mut crowd, Vec3::new(4.0, 11.0, 4.0), 1.0 / 200.0) {
                messages += 1;
                for s in n {
                    normal[s.npc as usize] += 1;
                }
                for s in c {
                    close[s.npc as usize] += 1;
                }
            }
        }
        assert_eq!(link.linked(), 20);
        assert!(crowd.npcs.iter().all(|n| n.linked));
        for k in 0..20 {
            assert!(
                (90..=100).contains(&normal[k]),
                "{k} : {} pour tous",
                normal[k]
            );
            assert!(
                (370..=400).contains(&close[k]),
                "{k} : {} rapprochées",
                close[k]
            );
            // (Sous les 280 par seconde qu'accepte le relais, `zones::POS_MAX_HZ`.)
            let per_s = (normal[k] + close[k]) as f32 / 2.0;
            assert!(per_s < 280.0, "{per_s}");
        }
        // (Au plus un message toutes les 1/256 s : à 200 images par seconde, un par image.)
        assert!(messages <= 400, "{messages}");
        // Arrêtés : ils redeviennent des PNJ de la foule.
        link.release(&mut crowd);
        assert!(crowd.npcs.iter().all(|n| !n.linked));
    }

    /// Le personnage caché n'est jamais connecté ; une foule qui se remplit en donne d'autres
    /// jusqu'au nombre voulu ; moins voulus, les derniers redeviennent des PNJ de la foule.
    #[test]
    fn the_first_npcs_are_linked_but_never_the_hidden_one() {
        let at: Vec<Vec3> = (0..6).map(|k| Vec3::new(k as f32, 11.0, 0.0)).collect();
        let mut crowd = Crowd::standing(&at[..3]);
        crowd.npcs[0].hidden = true;
        let mut link = Link::new(settings(4));
        link.update(&mut crowd, Vec3::ZERO, 0.01);
        assert_eq!(link.linked(), 2);
        assert!(!crowd.npcs[0].linked && crowd.npcs[1].linked && crowd.npcs[2].linked);
        crowd.npcs.extend(Crowd::standing(&at[3..]).npcs);
        link.update(&mut crowd, Vec3::ZERO, 0.01);
        assert_eq!(link.linked(), 4);
        assert!(crowd.npcs[4].linked && !crowd.npcs[5].linked);
        link.set(&mut crowd, settings(1));
        assert_eq!(link.linked(), 1);
        assert_eq!(
            crowd.npcs.iter().map(|n| n.linked).collect::<Vec<_>>(),
            vec![false, true, false, false, false, false]
        );
    }

    /// Mesure à la main, par le vrai chemin : un relais sur cette machine, un OP (son jeu :
    /// `BuildNet`) qui mène une foule debout de 300 ou 500 PNJ connectés, sur une ligne
    /// parfaite, médiocre, mauvaise. Au journal : ce que dit le relais (`minelib_relay::pnj`)
    /// et le jeu ; ici, l'écart entre deux positions d'un même PNJ reçues par l'OP (ce que son
    /// lissage doit couvrir).
    /// `cargo test --release -p minelib mesure_pnj_connectes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn mesure_pnj_connectes() {
        use minelib_net::client::{Client, Cmd, Event};
        struct Out;
        impl log::Log for Out {
            fn enabled(&self, _: &log::Metadata) -> bool {
                true
            }
            fn log(&self, r: &log::Record) {
                let m = r.args().to_string();
                if m.starts_with("PNJ connectés") {
                    eprintln!("    {m}");
                }
            }
            fn flush(&self) {}
        }
        if log::set_boxed_logger(Box::new(Out)).is_ok() {
            log::set_max_level(log::LevelFilter::Info);
        }
        let wait = |c: &Client, pred: &dyn Fn(&Event) -> bool| -> Event {
            let t = std::time::Instant::now();
            loop {
                if let Some(e) = c.poll() {
                    if pred(&e) {
                        return e;
                    }
                }
                assert!(t.elapsed().as_secs() < 30, "délai dépassé");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let runs: [(usize, &str); 3] = [(300, ""), (300, "mediocre"), (500, "mauvaise")];
        for (count, line) in runs {
            let dir = std::env::temp_dir().join(format!("minelib-mesure-pnj-{}", rand_u32()));
            let h = minelib_relay::start(minelib_relay::Config {
                dir: dir.clone(),
                bind: "127.0.0.1:0".into(),
                pow_bits: 4,
                name: "essai".into(),
            })
            .unwrap();
            let pseudo = format!("Op{}", rand_u32() % 100_000);
            let c = Client::spawn(h.addr.to_string(), Some(h.public));
            c.send(Cmd::Register {
                pseudo: pseudo.clone(),
                password: "motdepasse".into(),
            });
            let l = match wait(&c, &|e| matches!(e, Event::Link(_))) {
                Event::Link(l) => l,
                _ => unreachable!(),
            };
            wait(&c, &|e| matches!(e, Event::LoggedIn { .. }));
            c.send(Cmd::Host {
                kind: 1,
                name: "Monde".into(),
                map: "monde".into(),
                map_sig: [6; 32],
                max_players: 0,
                seed: 0,
                terrain: 0,
            });
            wait(&c, &|e| matches!(e, Event::Hosted(_)));
            let mut b = crate::buildnet::BuildNet::new(l, pseudo, true);
            let mut world = minelib_world::World::new(0);
            // Une foule debout autour de l'OP, comme `/npc stresstest` (de 6 à 150 blocs).
            let mut seed = 7u32;
            let mut rnd = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 8) as f32 / (1u32 << 24) as f32
            };
            let at: Vec<Vec3> = (0..count)
                .map(|_| {
                    let a = rnd() * std::f32::consts::TAU;
                    let r = 6.0 + 144.0 * rnd().sqrt();
                    Vec3::new(a.cos() * r, 70.0, a.sin() * r)
                })
                .collect();
            let mut crowd = Crowd::standing(&at);
            let mut words = vec![count.to_string()];
            if !line.is_empty() {
                words.push(line.into());
            }
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let mut link = Link::new(Settings::parse(&words).unwrap());
            eprintln!("{count} PNJ connectés, {} :", link.settings.line_text());
            let me = Vec3::new(0.5, 70.0, 0.5);
            let mut last: std::collections::HashMap<u64, std::time::Instant> = Default::default();
            // Par distance à l'OP : à 2 chunks au plus (chaque position lui vient), de 3 à 6
            // (une sur quatre), au-delà (une sur vingt, `zones::Build::nearby`).
            let mut gaps: [Vec<f32>; 3] = Default::default();
            let ring = |k: usize| {
                let (a, m) = (at[k], me);
                let d = ((a.x / 16.0).floor() - (m.x / 16.0).floor())
                    .abs()
                    .max(((a.z / 16.0).floor() - (m.z / 16.0).floor()).abs());
                match d as i32 {
                    0..=2 => 0,
                    3..=6 => 1,
                    _ => 2,
                }
            };
            let start = std::time::Instant::now();
            let mut prev = start;
            while start.elapsed().as_secs_f32() < 25.0 {
                let now = std::time::Instant::now();
                let dt = now.duration_since(prev).as_secs_f32();
                prev = now;
                let _ = b.update(&mut world, me, (0.0, 0.0), 0.0, 0.0, 200.0, dt);
                for (n, cl) in link.update(&mut crowd, me, dt) {
                    b.send_crowd_link(&n, &cl);
                }
                while let Some(e) = c.poll() {
                    if let Event::FromZone { peer, chunk, data } = e {
                        if let Some(minelib_net::game::BuildMsg::Poses(p)) =
                            minelib_net::game::decode(&data)
                        {
                            let t = std::time::Instant::now();
                            for (id, _, _) in
                                minelib_net::poses::unpack_poses(&p).unwrap_or_default()
                            {
                                if id & minelib_net::game::CROWD_LINK_BIT == 0 {
                                    continue;
                                }
                                if let Some(l) = last.insert(id, t) {
                                    if start.elapsed().as_secs_f32() > 5.0 {
                                        let k = (id & 511) as usize;
                                        gaps[ring(k)]
                                            .push(t.duration_since(l).as_secs_f32() * 1000.0);
                                    }
                                }
                            }
                        }
                        b.receive(peer, chunk, &data, &mut world);
                    }
                }
                link.heard(b.take_heard());
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
            eprintln!(
                "    OP : {} PNJ vus. Écart entre deux positions d'un même PNJ :",
                b.others.len()
            );
            let names = ["à 2 chunks au plus", "de 3 à 6 chunks", "plus loin"];
            for (i, g) in gaps.iter_mut().enumerate() {
                g.sort_by(|a, b| a.total_cmp(b));
                let q = |f: f32| {
                    g.get(((g.len() as f32 - 1.0) * f) as usize)
                        .copied()
                        .unwrap_or(0.0)
                };
                let n = (0..count).filter(|&k| ring(k) == i).count();
                eprintln!(
                    "      {} ({n} PNJ) : médiane {:.0} ms, 9 sur 10 sous {:.0} ms, 99 sur 100 \
                     sous {:.0} ms, au plus {:.0} ms",
                    names[i],
                    q(0.5),
                    q(0.9),
                    q(0.99),
                    q(1.0)
                );
            }
            drop(c);
            drop(h);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    fn rand_u32() -> u32 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.subsec_nanos() ^ d.as_secs() as u32)
    }

    /// La ligne rend dans l'ordre : une position perdue repart après environ un aller-retour,
    /// celles qui la suivent l'attendent et arrivent ensuite d'un coup.
    #[test]
    fn a_lost_position_holds_back_those_behind_it() {
        let mut link = Link::new(Settings {
            count: 1,
            delay: 0.040,
            jitter: 0.020,
            loss: 0.1,
            fps: Some(100.0),
        });
        link.bots.push(Bot {
            index: 0,
            frame: 0.01,
            acc: 0.0,
            pos_timer: 0.0,
            close_timer: 0.0,
            others: 1,
            free_at: 0,
        });
        let sent = |k: u32| Sent {
            npc: 0,
            pos: Vec3::new(k as f32, 0.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            speed: 0.0,
            ping: 1,
        };
        for k in 0..2000 {
            link.clock = k as u64 * 10_000;
            link.confide(0, false, sent(k));
        }
        assert!(link.counts.lost > 100, "{}", link.counts.lost);
        let mut order = Vec::new();
        let mut last_at = 0;
        while let Some(Reverse(d)) = link.queue.pop() {
            assert!(d.at >= last_at);
            last_at = d.at;
            order.push((d.sent.pos.x as u32, d.at));
        }
        // Dans l'ordre où elles sont parties.
        assert!(order.windows(2).all(|w| w[0].0 < w[1].0));
        // Jamais avant le retard ; une perte coûte un aller-retour de plus à elle et à celles
        // qui la suivaient de près (elles arrivent ensemble).
        let waits: Vec<u64> = order
            .iter()
            .map(|(k, at)| at - *k as u64 * 10_000)
            .collect();
        assert!(waits.iter().all(|&w| w >= 40_000));
        assert!(waits.iter().any(|&w| w >= 40_000 + 90_000));
        let together = order.windows(2).filter(|w| w[0].1 == w[1].1).count();
        assert!(together > 100, "{together}");
    }

    #[test]
    fn settings_are_read_from_the_command() {
        let s =
            Settings::parse(&["300", "pertes=2", "retard=40ms", "gigue=30", "ips=144"]).unwrap();
        assert_eq!(s.count, 300);
        assert!((s.loss - 0.02).abs() < 1e-6);
        assert!((s.delay - 0.04).abs() < 1e-6);
        assert!((s.jitter - 0.03).abs() < 1e-6);
        assert_eq!(s.fps, Some(144.0));
        let m = Settings::parse(&["10", "mediocre"]).unwrap();
        assert_eq!((m.loss, m.delay, m.jitter), (0.02, 0.040, 0.030));
        assert!(Settings::parse(&["0"]).is_err());
        assert!(Settings::parse(&["501"]).is_err());
        assert!(Settings::parse(&["5", "vite=3"]).is_err());
        assert!(Settings::parse(&["5", "pertes=x"]).is_err());
        // Bornées.
        let b = Settings::parse(&["5", "pertes=90", "retard=5000", "ips=99999"]).unwrap();
        assert_eq!(
            (b.loss, b.delay, b.fps),
            (LOSS_MAX, DELAY_MAX, Some(FPS_MAX))
        );
    }
}
