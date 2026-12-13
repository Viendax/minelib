//! Côté jeu : un fil de fond parle au relais (connexion, inscription, 2FA, liste des
//! parties) pour que l'interface ne se fige jamais. Le jeu envoie des `Cmd` et lit des
//! `Event` à chaque image.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

/// Version du jeu (numéro des versions publiées), annoncée au relais : il ne fait jouer
/// ensemble que des jeux de la même version. Réglée par le jeu au démarrage.
pub static GAME_VERSION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

use anyhow::{anyhow, Result};
use ed25519_dalek::Signer;

use crate::crypto;
use crate::proto::{self, ErrorCode, Request, Response, ServerEntry};
use crate::transport::{Channel, Inbound, Incoming};

/// Délai pour joindre le relais et pour chaque réponse.
const TIMEOUT: Duration = Duration::from_secs(10);
/// (v344) Une réponse en retard (voir `Worker::late`) est attendue au plus ce temps après le
/// délai de sa requête.
const LATE_KEEP: Duration = Duration::from_secs(120);

/// (v344) Ce qu'on dit d'un message du relais qu'on ne sait pas lire.
const UNREADABLE: &str = "message du relais illisible : il n'a sans doute pas la même version \
                          du jeu que toi (son hôte doit relancer son jeu pour qu'il se mette à \
                          jour)";

/// (v344) L'erreur vient-elle d'un message qu'on ne sait pas lire (format d'une autre
/// version) ?
fn unreadable(e: &anyhow::Error) -> bool {
    e.chain()
        .any(|c| c.downcast_ref::<postcard::Error>().is_some())
}
/// Ping régulier pour garder la session ouverte.
const KEEPALIVE: Duration = Duration::from_secs(20);
/// Mesure de l'aller-retour jusqu'au relais (envoyée au relais).
const RTT_EVERY: Duration = Duration::from_secs(2);
/// (v314) Un relais dont plus rien n'arrive depuis ce temps est tenu pour perdu : ni
/// message, ni sonde (il en envoie une toutes les 4 s), ni réponse à nos pings (toutes les
/// 2 s, toutes les 5 s quand ils restent sans réponse). Avant, un relais disparu sans
/// fermer sa connexion (PC éteint, réseau coupé) n'était remarqué qu'au bout des 30 s que
/// le tunnel iroh laisse à une connexion muette ; le jeu ne cherchait rien d'autre pendant
/// ce temps.
const SILENCE_MAX: Duration = Duration::from_secs(10);
/// (v314) … et il faut qu'un ping parti après le dernier message reçu soit resté sans
/// réponse ce temps-là : un jeu qui sort de veille (ou d'un long calcul) laisse au relais
/// le temps de répondre avant de le croire perdu.
const SILENCE_PING: Duration = Duration::from_secs(3);

/// (Secours) Un texte à ne jamais écrire dans un journal (une clé de secours) : `Debug` ne le
/// montre pas.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// (Propriétaire) Ce que le propriétaire du jeu fait faire au relais (`Cmd::Owner`).
#[derive(Debug, Clone, PartialEq)]
pub enum OwnerCmd {
    /// `/fps certif` : certifier une carte FPS, ou lui retirer sa certification.
    Certify { sig: [u8; 32], on: bool },
    /// `/fps certifplayer` : donner (ou retirer) à ce joueur le droit de certifier.
    Delegate { pseudo: String, on: bool },
    /// `/forwarder invite|list|remove`.
    PasseurInvite { uses: u8 },
    PasseurList,
    PasseurRemove { pseudo: String },
}

#[derive(Debug, Clone)]
pub enum Cmd {
    Register {
        pseudo: String,
        password: String,
    },
    Login {
        pseudo: String,
        password: String,
        totp: Option<u32>,
        /// Coffre du compte gardé sur ce PC : sur un relais qui ne connaît pas le compte,
        /// il y est réinscrit tel quel (même clé, même pseudo).
        backup: Option<Vec<u8>>,
        /// Jeton d'appareil de confiance pour ce compte (pas de 2FA).
        device: Option<[u8; 32]>,
    },
    /// (v425) Cherche le relais et s'y présente (bonjour), sans compte, pendant que le jeu
    /// prépare la connexion automatique (fichiers de connexion liés au matériel de ce PC,
    /// lu par PowerShell sous Windows) : la connexion au compte qui suit n'a plus à le
    /// chercher. Rien si une connexion est déjà ouverte. Une erreur n'est pas dite au jeu :
    /// la connexion au compte réessaie, et dit les siennes comme avant.
    Warm,
    /// Connexion de garant au relais qui a repris le monde du joueur, avec le certificat de
    /// la clé de son compte (voir `Request::GarantLogin`).
    GarantLogin {
        cert: crate::sovereign::Cert,
        key: ed25519_dalek::SigningKey,
    },
    /// Entre comme témoin chez le relais de secours d'un monde (voir
    /// `Request::WitnessLogin`).
    WitnessLogin {
        cert: crate::sovereign::Cert,
        key: ed25519_dalek::SigningKey,
    },
    /// (v146) Au fond d'un pays : quitte la partie au relais du monde sans quitter le monde
    /// (ses provinces le servent), puis ferme la connexion (`Event::Dozed`).
    Doze {
        room: u64,
    },
    /// (v146) Revient au relais du monde (connexion neuve) après `Doze` : certificat de la
    /// clé du compte signé par ce relais, et cette clé. Comme une reprise : `TakenOver`.
    Wake {
        room: u64,
        cert: crate::sovereign::Cert,
        key: ed25519_dalek::SigningKey,
    },
    /// Reprend le monde sur son relais de secours (le relais du monde est tombé) : le
    /// certificat de la clé du compte signé par l'ancien relais du monde, et cette clé.
    Takeover {
        cert: crate::sovereign::Cert,
        key: ed25519_dalek::SigningKey,
        /// Le relais de secours attendu (voir `StandbyAt`) : il doit prouver qu'il a le
        /// droit de servir le monde (`crate::guard::Proof`), sinon on n'y entre pas.
        expect: Option<crate::proto::StandbyAt>,
    },
    /// Entre dans un relais de région avec le billet du relais du monde (et le certificat
    /// de la clé du compte, voir `crate::sovereign`).
    ShardLogin {
        room: u64,
        pseudo: String,
        expires: u64,
        sig: Vec<u8>,
        cert: Option<crate::sovereign::Cert>,
    },
    /// Hôte d'un relais de région rattaché à une province (v138) : entre chez le relais de
    /// la province avec le jeton du relais du monde (voir `proto::province_token`).
    RegionHost {
        room: u64,
        region: [i32; 2],
        slot: u16,
        pseudo: String,
        signer: [u8; 32],
        token: [u8; 32],
    },
    /// Relais de secours d'une province (v141) : suit le relais de la province avec le
    /// jeton du relais du monde (voir `proto::follow_token`).
    ProvinceFollow {
        room: u64,
        province: [i32; 2],
        epoch: u64,
        pseudo: String,
        signer: [u8; 32],
        token: [u8; 32],
        /// (v144) Où joindre le relais de secours lui-même.
        node: [u8; 32],
        addr: String,
        key: [u8; 32],
    },
    /// (v143) Hôte d'une province d'un pays (ou de son relais de secours) : entre chez le
    /// relais du pays avec le jeton du relais du monde (voir `proto::child_token`).
    ProvinceChild {
        room: u64,
        province: [i32; 2],
        size: i32,
        epoch: u64,
        pseudo: String,
        signer: [u8; 32],
        token: [u8; 32],
        standby: bool,
    },
    TotpBegin,
    TotpConfirm(u32),
    TotpDisable(u32),
    Servers(u8),
    /// (v434) Les parties ou mondes à liste d'invités des autres relais où ce compte peut
    /// entrer (`Request::GuestServers`, signé par la clé du compte) : `Event::GuestServers`.
    GuestServers(u8),
    /// (v442) L'état de ses propres mondes sur ce relais (`Request::WorldStates` : fermé ou
    /// public, gardé au dépôt ou non) : `Event::WorldStates`. Seulement à un relais de niveau
    /// `proto::WORLD_LISTS_LEVEL`.
    WorldStates,
    /// (v442) Les mondes publics des relais éteints que ce relais connaît, lus au dépôt
    /// (`Request::StoredServers`) : `Event::StoredServers`. Même niveau.
    StoredServers,
    Logout,
    /// Ouvre une partie hébergée par ce jeu.
    Host {
        kind: u8,
        name: String,
        map: String,
        map_sig: [u8; 32],
        max_players: u16,
        /// (v330) Monde de construction : sa graine et sa clé de terrain (voir
        /// `Request::Host`) ; 0 en FPS.
        seed: u64,
        terrain: u64,
    },
    RoomStarted(bool),
    RoomPaused(bool),
    Join(u64),
    /// (v350) Réveille un monde endormi depuis la copie du relais (sa clé) : seulement si le
    /// relais a dit son niveau (`Event::RelayLevel`, `proto::RELAY_LEVEL`).
    WakeKept(String),
    /// (v432) Réveille un monde endormi, au besoin depuis sa copie chez les gardiens du dépôt
    /// (`Request::WakeStored`) : seulement si le relais a dit le niveau
    /// `proto::WORLDS_STORED_LEVEL`. `Event::Fetching` tant qu'il n'est pas prêt (redemander).
    WakeStored {
        home: [u8; 32],
        world: String,
    },
    Leave,
    /// (v505) La famille de ce jeu pour le FPS en ligne (`proto::FAMILLE_*` : avec quoi il
    /// vise) : dite au relais s'il la connaît (niveau `FAMILLE_LEVEL`), puis redite à chaque
    /// entrée du compte, avant chaque recherche, et au relais d'une partie où l'on entre en
    /// visiteur.
    Famille(u8),
    /// Cherche une partie FPS sur cette carte (ou en ouvre une).
    Search {
        map_sig: [u8; 32],
        map: String,
        players: u8,
    },
    Report(String),
    /// (v307) Signale la carte de la partie FPS en cours.
    MapReport,
    /// (v311) Le créateur supprime le monde de construction où il est (code de double
    /// authentification si son compte en a une).
    DeleteWorld(Option<u32>),
    Unreport(String),
    GarantAvailable(bool),
    /// Hôte d'une partie FPS : demande des passeurs pour ses joueurs (groupés par équipe).
    FastWant(Vec<Vec<u64>>),
    /// Sert (ou non) de passeur aux parties des autres (`crate::fast`), sans s'annoncer
    /// garant. (`GarantAvailable` le fait aussi : qui peut être garant peut être passeur.)
    Passeur(bool),
    /// (v320) Silence complet du relais au-delà duquel on le tient pour perdu (lien par
    /// des passeurs : plus long).
    Patience(Duration),
    /// (v345) Pour la prochaine connexion (`Login`) : ce que le relais de ce PC garde du
    /// compte, à faire déménager entier (2FA comprise) si le relais joint est officiel.
    MoveHome(Option<MoveHome>),
    /// (v326) Nouveau monde de construction qui fait place en supprimant le monde `replace`
    /// (celui que dit `Event::WorldLimit`), avec le code de double authentification si le
    /// compte en a une.
    HostReplacing {
        name: String,
        map: String,
        map_sig: [u8; 32],
        replace: String,
        code: Option<u32>,
        seed: u64,
        terrain: u64,
    },
    /// (v325) Réveille le monde endormi `world` (son entrée dans la liste) : il garde son
    /// créateur, ses OP, ses bannis, sa liste blanche ; son contenu est la copie en ligne
    /// de ce jeu (`map_sig`), jamais une version solo.
    WakeWorld {
        name: String,
        map: String,
        map_sig: [u8; 32],
        world: String,
        /// (v330) Ce que la copie en sait (0 : rien ; le relais le garde).
        seed: u64,
        terrain: u64,
    },
    /// (v320) Passeur sans joueur (`minelib-relay --passeur`), à dire avant `Passeur(true)` :
    /// son adresse publique (un serveur la connaît, il n'a pas de box à interroger) et son
    /// port UDP (0 : n'importe lequel).
    PasseurAt {
        ip: Option<std::net::Ipv4Addr>,
        port: u16,
    },
    GarantReady,
    Conflict {
        player: u64,
        seq: u32,
        host_pos: [f32; 3],
        audit_pos: [f32; 3],
        proof: bool,
    },
    Vote {
        conflict: u64,
        auditor_right: bool,
    },
    Ban {
        pseudo: String,
        reason: String,
    },
    /// Garant arbitre : verdict de l'affaire.
    Verdict {
        case: u64,
        guilty: bool,
    },
    /// OP du serveur de construction : `proto::SERVER_…`.
    ServerAdmin {
        action: u8,
        pseudo: String,
        reason: String,
    },
    MatchResult(Vec<u8>),
    /// Garant vérificateur : triche prouvée en rejouant (voir `Request::CheatFound`).
    CheatFound {
        pseudo: String,
        kind: u8,
        detail: String,
    },
    Leaderboard {
        friends: bool,
    },
    /// (v315) La suite du classement mondial, à partir du rang `from` (compté de zéro).
    LeaderboardMore {
        from: u32,
    },
    Friend {
        pseudo: String,
        add: bool,
    },
    /// (v231) Invite un ami dans le monde de construction où l'on est.
    Invite(String),
    /// (v231) Statut vu par ses amis : invisible ou non.
    Presence(bool),
    /// (v231) Refuse la demande d'ami de ce joueur.
    FriendDecline(String),
    /// (v242) Réponse à l'invitation de `from` (`proto::INVITE_ACCEPT`, `INVITE_DECLINE`,
    /// `INVITE_IGNORE`).
    InviteReply {
        from: String,
        reply: u8,
    },
    /// (v240) Défi pour une connexion par clé d'accès (nouvelle connexion au relais) :
    /// `Event::PasskeyChallenge`.
    PasskeyChallenge,
    /// (v240) Clé d'accès signée (sur la connexion du défi) : `Event::PasskeyOk`.
    PasskeyLogin {
        pseudo: String,
        id: Vec<u8>,
        authenticator_data: Vec<u8>,
        signature: Vec<u8>,
    },
    /// (v240) Compte connecté : nouvelle clé d'accès, ses clés, en retirer une
    /// (`Event::Passkeys`).
    PasskeyAdd {
        id: Vec<u8>,
        authenticator_data: Vec<u8>,
        vault: Vec<u8>,
        name: String,
    },
    PasskeyList,
    PasskeyRemove(Vec<u8>),
    /// Lobby (`proto::PARTY_*`).
    Party {
        action: u8,
        pseudo: String,
    },
    /// Envoie son skin (PNG) au relais.
    SkinPut(Vec<u8>),
    /// Demande le skin d'un joueur.
    SkinGet(String),
    Maps,
    /// Envoie une carte au relais (s'il ne l'a pas déjà).
    UploadMap {
        sig: [u8; 32],
        name: String,
        bytes: Vec<u8>,
        /// Carte de partie FPS en ligne (proposée à tous).
        fps: bool,
    },
    DownloadMap([u8; 32]),
    /// (v340) Certifie une carte FPS (ou lui retire sa certification) : compte
    /// `proto::CERTIFIER` seulement. Réponse : `Event::MapCertified`, ou `Event::Error`.
    MapCertify {
        sig: [u8; 32],
        on: bool,
    },
    /// (Dépôt) Le compte `proto::CERTIFIER` donne à un joueur (ou lui retire) le droit de
    /// certifier les cartes à sa place (`/fps certifplayer`) : la liste, signée par lui, est
    /// rangée au dépôt. Réponse : `Event::CertifPlayer`, ou `Event::Error`.
    CertifPlayer {
        pseudo: String,
        on: bool,
    },
    /// (Dépôt) Ce compte a-t-il reçu ce droit ? Réponse : `Event::CertifRight`.
    CertifRight,
    /// (v442) Les cartes que ce relais dit certifiées et que la liste signée de ce compte n'a
    /// pas (certifiées avant que cette liste existe) y sont ajoutées, puis la liste est rangée
    /// au dépôt (`depot::CERTIFS`) : tous les relais la retrouvent. À n'envoyer qu'au relais de
    /// ce PC, par un compte qui a le droit de certifier. Réponse : `Event::CertifsPosted` si la
    /// liste a changé, sinon rien.
    CertifSync,
    /// (v464) Le propriétaire reprend ce que ce compte avait fait en son nom avant que sa clé
    /// `key` soit inscrite dans le jeu : les joueurs à qui il avait donné le droit de certifier
    /// et les cartes qu'il certifiait (ses listes signées au dépôt) entrent dans celles de la
    /// clé, par des actes du propriétaire, sans rien dire au joueur. Seulement ce qui manque.
    /// À n'envoyer qu'au relais de ce PC. Réponse : `Event::OwnerAdopted`.
    OwnerAdopt {
        key: ed25519_dalek::SigningKey,
    },
    /// (v446) File commune : entre en visiteur dans la partie FPS `room` qui attend des joueurs
    /// sur ce relais (un autre que le sien), par la clé du compte : ni mot de passe, ni coffre
    /// ne partent. `avoid` : les joueurs que ce compte a signalés (le relais n'en reçoit que
    /// des empreintes courtes, `proto::avoid_mark`). Réponse : `Identity`, `LoggedIn` puis
    /// `Joined`, ou `Error` (la partie ne le prend pas, relais injoignable).
    Visit {
        pseudo: String,
        key: ed25519_dalek::SigningKey,
        room: u64,
        map_sig: [u8; 32],
        avoid: Vec<String>,
    },
    /// (v446) Les joueurs que ce compte a signalés, tels que le jeu les garde : le relais les
    /// ajoute aux siens pour la recherche d'une partie. Réponse : `Event::Avoids`, la liste
    /// complète. Rien avec un relais d'avant la file commune.
    Avoids(Vec<String>),
    /// (v446) Dit au relais du compte que la partie du relais de cette clé, où il venait de
    /// nous envoyer, ne nous a pas pris : il ne nous le propose plus pendant un moment. Rien
    /// avec un relais d'avant la file commune.
    VisitFailed([u8; 32]),
    /// (v449) Liaison directe ami par ami (`Request::DirectLink`) : dit au relais si l'on
    /// accepte la liaison avec son propriétaire `owner` (`node` : notre nœud à part pour cet
    /// essai), ou demande où on en est (`node` vide). Réponse : `Event::DirectLink`. Rien
    /// avec un relais d'avant.
    DirectLink {
        owner: String,
        node: Option<[u8; 32]>,
    },
    /// (Propriétaire) Un acte du propriétaire du jeu, signé par sa clé `key`
    /// (`proto::OWNER_KEYS`) et envoyé par une connexion à part, où aucun compte ne se
    /// connecte : le relais ne sait pas quel compte l'envoie. Réponse : l'événement de ce
    /// qu'il fait (`MapCertified`, `CertifPlayer`, `ServerAdmin`), ou `Error`.
    Owner {
        key: ed25519_dalek::SigningKey,
        act: OwnerCmd,
    },
    /// (Secours) Nouvelle clé de secours du compte connecté : la sauvegarde de secours est
    /// rangée au dépôt, l'ancienne effacée, et l'ancienne clé ne vaut plus. `code` : un code
    /// de la double authentification ; sans, seulement juste après l'avoir activée.
    /// Réponse : `Event::RecoveryKey`.
    RecoveryNew {
        code: Option<u32>,
    },
    /// (Secours) Retrouver son compte avec sa clé de secours, et lui donner un nouveau mot de
    /// passe. Réponse : `Event::Recovered`, puis la connexion (`Event::LoggedIn`).
    Recover {
        key: Secret,
        password: Secret,
    },
    Caps(crate::proto::GarantCaps),
    /// (v244) Foudre de Zeus légendaire du serveur de construction (`Request::Zeus`) : ce
    /// qu'en dit le relais arrive par `Event::Zeus`.
    Zeus {
        seq: u32,
        act: u8,
        chunk: [i32; 2],
        seed: u32,
        charges: u8,
    },
    /// (v352) Passeur avec de la place : il prend, en tâche de fond, les cartes que peu de
    /// machines gardent (`Request::MapsToKeep`), pour les servir aussi.
    KeepMaps,
    /// (v352) Fin d'une carte prise aux machines qui l'ont, en tâche de fond : pour le jeu
    /// (`show` : `Event::MapDownloaded`, ou le relais seul s'il a fallu), ou gardée
    /// seulement. Interne au fil du relais.
    #[doc(hidden)]
    MapFetched {
        sig: [u8; 32],
        show: bool,
        got: std::result::Result<Vec<u8>, String>,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Premier contact avec ce relais : sa clé, à retenir.
    Pinned([u8; 32]),
    /// Étape en cours (affichage).
    Progress(&'static str),
    /// (v432) Le monde demandé (`Cmd::WakeStored`) n'est pas encore prêt : `done` morceaux de
    /// sa copie sur `total` (0 sur 0 : le relais vérifie qu'il n'est pas ouvert ailleurs).
    Fetching {
        done: u32,
        total: u32,
    },
    /// Coffre chiffré du compte, à garder sur ce PC (réinscription sur un autre relais).
    AccountBackup {
        pseudo: String,
        vault: Vec<u8>,
    },
    /// (v344) Le compte vient d'être copié sur ce relais (il ne l'avait pas) avec le coffre
    /// gardé sur ce PC : sans sa double authentification, qui ne se copie pas.
    AccountCopied {
        pseudo: String,
        relay: String,
    },
    /// (v345) Le compte est sur ce relais officiel avec sa double authentification : il y a
    /// déménagé (`MoveHome`), ou il l'y avait déjà. `key` : la clé du relais.
    AccountMoved {
        pseudo: String,
        relay: String,
        key: [u8; 32],
    },
    LoggedIn {
        pseudo: String,
        fingerprint: String,
        totp: bool,
    },
    /// Cet appareil est de confiance pour ce compte (la 2FA ne sera plus demandée) : jeton
    /// à garder.
    DeviceTrusted {
        pseudo: String,
        token: [u8; 32],
    },
    /// Le compte demande un code de double authentification.
    NeedTotp,
    TotpSecret {
        secret: Vec<u8>,
        uri: String,
    },
    TotpOn,
    TotpOff,
    Servers(Vec<ServerEntry>),
    /// (v434) Réponse à `Cmd::GuestServers`.
    GuestServers {
        kind: u8,
        list: Vec<ServerEntry>,
    },
    /// (v442) Réponse à `Cmd::WorldStates` : la clé de chacun de ses mondes sur ce relais et
    /// son état (`proto::WORLD_CLOSED`…).
    WorldStates(Vec<(String, u8)>),
    /// (v442) Réponse à `Cmd::StoredServers`.
    StoredServers(Vec<ServerEntry>),
    LoggedOut,
    Error(String),
    /// Relais injoignable (réseau, relais éteint) : pas une erreur du joueur, on peut
    /// réessayer.
    Offline(String),
    /// Session ouverte : file pour envoyer des données de jeu sans attendre
    /// (`transport::push` d'un `Request::ToHost`, `ToPeer` ou `Broadcast`).
    Link(Sender<Inbound>),
    /// Relais joint : son adresse et sa clé (pour une deuxième connexion, de garant).
    Relay {
        addr: String,
        key: [u8; 32],
    },
    Hosted(u64),
    /// (v325) Clé du monde de construction où l'on vient d'entrer (avant `Hosted` ou
    /// `Joined`).
    World(String),
    /// (v325) Le relais n'a pas ouvert (ou pas réveillé) ce monde de construction : pourquoi.
    HostRefused(String),
    /// (v326) Ce nouveau monde ne s'ouvre qu'en supprimant le plus ancien monde endormi du
    /// joueur (`world`, nommé `name`), qu'il confirme (`Cmd::HostReplacing`) ; `totp` : avec
    /// un code de double authentification.
    WorldLimit {
        world: String,
        name: String,
        totp: bool,
    },
    Joined {
        room: u64,
        host: String,
        map: String,
        map_sig: [u8; 32],
    },
    Left,
    Reported(String),
    Unreported(String),
    BanDone(String),
    /// Garant arbitre : une affaire à juger (les pièces suivent).
    Arbitrate {
        case: u64,
        map_sig: [u8; 32],
        map: String,
    },
    Evidence {
        case: u64,
        part: u16,
        of: u16,
        data: Vec<u8>,
    },
    /// Réponse d'une commande d'OP (texte à afficher).
    ServerAdmin(String),
    /// (v345) Invitation de passeurs donnée par le relais (`SERVER_PASSEUR_INVITE`) : la
    /// ligne à mettre dans la commande d'installation d'un passeur sans joueur
    /// (`minelib_p2p::invitation`), ou le secret seul si le relais n'a pas de nœud iroh.
    PasseurInvitation(String),
    /// (v349) Mondes endormis que le relais a oubliés pour faire de la place, dont ce compte
    /// est le créateur ou garde le dernier état : sa copie peut devenir un monde solo.
    WorldsForgotten(Vec<proto::ForgottenWorld>),
    /// (v350) Ce que sait faire le relais connecté (`proto::RELAY_LEVEL`).
    RelayLevel(u32),
    /// (v344) Réponse à `SERVER_RESPAWN` : un placement (`BuildSpawn`) suit, ou non (point
    /// d'apparition du monde : tout de suite). Rien au tchat.
    RespawnReply {
        placed: bool,
    },
    /// Exclu du serveur (banni), avec la raison.
    Kicked(String),
    /// (v311) Suppression du monde : le compte a la double authentification, il faut un
    /// code (ou celui donné est faux).
    DeleteWorldCode,
    /// Tué par un OP du serveur (`/kill`).
    Slain(String),
    /// Mode de jeu imposé par un OP (`by`), ou par défaut du serveur (`by` vide).
    SetGamemode {
        mode: String,
        by: String,
    },
    /// Position qu'on avait sur ce serveur de construction (à l'arrivée). (v318) En double
    /// précision, sur la carte bouclée.
    BuildSpawn {
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
    },
    /// Heure du serveur de construction.
    SetTime {
        hours: f32,
        fixed: bool,
    },
    /// (v229) Météo du serveur de construction (voir `Response::SetWeather`).
    SetWeather {
        kind: u8,
        left: f32,
        fixed: bool,
    },
    /// (v353) Les OP du serveur de construction où l'on est, créateur compris, en minuscules
    /// (voir `Response::Ops`).
    Ops(Vec<String>),
    /// (v328) La graine du monde du serveur de construction : verrouillée, et ce que ce
    /// joueur peut en faire (voir `Response::SeedLock`). (v330) `seed` : la graine, à qui
    /// peut la voir (0 sinon, ou si le relais ne la connaît pas).
    SeedLock {
        locked: bool,
        allowed: bool,
        seed: u64,
    },
    /// (v330) Clé de terrain du monde de construction où l'on entre (avant `Hosted` ou
    /// `Joined`) : le relais la donne, elle n'est pas dans la carte. 0 : il ne la connaît pas
    /// (ou une partie FPS : la carte la porte).
    WorldTerrain(u64),
    /// (v244) Foudre de Zeus légendaire du serveur (voir `Response::Zeus`).
    Zeus {
        seq: u32,
        act: u8,
        why: u8,
        holder: String,
        charges: u8,
        sky_hits: u8,
        expires: u64,
        permit: Vec<u8>,
    },
    /// Réponse du relais à des modifications en masse (WorldEdit) : `error` vide si publiées.
    BulkDone {
        id: u32,
        error: String,
    },
    Leaderboard {
        friends: bool,
        list: Vec<crate::proto::RankEntry>,
        me: Option<crate::proto::RankEntry>,
    },
    /// (v315) La suite du classement mondial demandée par `Cmd::LeaderboardMore`.
    LeaderboardMore {
        from: u32,
        list: Vec<crate::proto::RankEntry>,
    },
    /// Amis, et s'ils sont en ligne.
    Friends(Vec<(String, bool)>),
    /// (v231) Où sont ses amis (même ordre que `Friends`, juste après lui), et les demandes
    /// d'ami reçues. (v242) Et les invitations pas encore répondues.
    FriendInfo {
        places: Vec<crate::proto::FriendPlace>,
        requests: Vec<String>,
        invites: Vec<crate::proto::WorldInvite>,
    },
    /// (v242) `by` a refusé notre invitation dans le monde `name`.
    InviteDeclined {
        by: String,
        name: String,
    },
    /// (v243) Partie FPS du serveur de construction ouverte (menée par `host`) ou fermée.
    /// (v322) `origin` : l'origine (en chunks) du jeu de son hôte.
    BuildMatch {
        host: String,
        open: bool,
        origin: [i32; 2],
    },
    /// (v243) Hôte de la partie FPS d'un serveur de construction : `peer` (`pseudo`) y entre
    /// ou en sort.
    MatchPeer {
        peer: u64,
        pseudo: String,
        joined: bool,
    },
    /// (v231) `from` vient de nous ajouter en ami (`mutual` : on l'avait ajouté ; sinon,
    /// c'est une demande).
    FriendAdded {
        from: String,
        mutual: bool,
    },
    /// (v231) Invitation de `from` dans son monde de construction `room` (`name`).
    Invited {
        from: String,
        room: u64,
        name: String,
    },
    /// (v231) Invitation envoyée à ce joueur.
    InviteSent(String),
    /// (v240) Défi à faire signer par une clé d'accès.
    PasskeyChallenge([u8; 32]),
    /// (v240) Clé d'accès vérifiée par le relais : son coffre (les clés du compte), et un
    /// jeton d'appareil de confiance.
    PasskeyOk {
        pseudo: String,
        vault: Vec<u8>,
        device: [u8; 32],
    },
    /// (v240) Clés d'accès du compte.
    Passkeys(Vec<crate::proto::PasskeyInfo>),
    PartyInvite(String),
    Skin {
        pseudo: String,
        png: Vec<u8>,
    },
    SkinChanged(String),
    Party {
        id: u64,
        members: Vec<String>,
    },
    /// (v505) La famille de la partie FPS où l'on entre (`room` 0 : celle de sa recherche,
    /// avant d'être envoyé dans la file commune), pourquoi elle n'est pas la sienne
    /// (`proto::FAMILLE_RAISON_*`) et jusqu'à quand (`Response::RoomFamily`).
    RoomFamily {
        room: u64,
        famille: u8,
        raison: u8,
        jusqu_a: u64,
    },
    PartyGo {
        room: u64,
        map: String,
        map_sig: [u8; 32],
    },
    /// (v446) File commune : une partie plus ancienne attend des joueurs sur la même carte,
    /// sur un autre relais. À quitter la sienne et y entrer en visiteur (`Cmd::Visit`, par
    /// une connexion à ce relais-là).
    SearchElsewhere {
        relay_key: [u8; 32],
        relay_node: [u8; 32],
        relay_name: String,
        room: u64,
        map: String,
        map_sig: [u8; 32],
    },
    /// (v446) Réponse à `Cmd::Avoids` : tous les joueurs que ce compte a signalés.
    Avoids(Vec<String>),
    /// (v449) Liaison directe ami par ami (`Response::DirectLink`) : le propriétaire du
    /// relais, s'il l'accepte avec nous, et son nœud à part quand les deux ont dit oui.
    DirectLink {
        owner: String,
        wanted: bool,
        node: Option<[u8; 32]>,
    },
    Maps(Vec<crate::proto::MapEntry>),
    /// Transfert de carte : (signature, fraction faite, envoi ou réception).
    MapProgress([u8; 32], f32, bool),
    MapUploaded([u8; 32]),
    /// (v340) Le relais a pris la certification demandée (`Cmd::MapCertify`).
    MapCertified {
        sig: [u8; 32],
        on: bool,
    },
    /// (Dépôt) Le droit de certifier a été donné (ou retiré) à ce joueur ; `total` : combien
    /// l'ont maintenant.
    CertifPlayer {
        pseudo: String,
        on: bool,
        total: usize,
    },
    /// (Dépôt) Ce compte a (ou non) reçu le droit de certifier les cartes.
    CertifRight(bool),
    /// (v442) La liste signée des cartes que ce compte certifie vient d'être rangée au dépôt :
    /// combien elle en a.
    CertifsPosted(usize),
    /// (v464) Le propriétaire a repris ce que ce compte avait fait en son nom (`Cmd::OwnerAdopt`) :
    /// combien de joueurs à qui il donnait le droit de certifier, et de cartes qu'il
    /// certifiait, sont entrés dans les listes de sa clé ; et combien n'ont pas pu.
    OwnerAdopted {
        rights: usize,
        maps: usize,
        failed: usize,
    },
    /// (Secours) La nouvelle clé de secours du compte : à montrer une fois, jamais gardée.
    RecoveryKey(Secret),
    /// (Secours) Compte retrouvé par sa clé de secours sur ce relais. `reset` : il y était
    /// (nouveau mot de passe, double authentification retirée) ; sinon il y a été inscrit.
    Recovered {
        pseudo: String,
        reset: bool,
    },
    MapDownloaded {
        sig: [u8; 32],
        bytes: Vec<u8>,
    },
    MapFailed([u8; 32], String),
    Zones {
        gained: Vec<[i32; 2]>,
        lost: Vec<[i32; 2]>,
    },
    FromZone {
        peer: u64,
        chunk: [i32; 2],
        data: Vec<u8>,
    },
    PeerJoined {
        peer: u64,
        pseudo: String,
        party: u64,
    },
    PeerLeft(u64),
    RoomClosed,
    Promoted {
        members: Vec<(u64, String)>,
        old_host: Option<u64>,
    },
    GarantTask {
        room: u64,
        map_sig: [u8; 32],
        map: String,
        members: Vec<(u64, String)>,
        standby: bool,
    },
    /// Garant extérieur d'un serveur de construction (voir `Response::BuildGarant`).
    BuildGarant(u64),
    /// Héberger le relais d'une région (voir `Response::ShardTask`).
    ShardTask {
        room: u64,
        region: [i32; 2],
        peer: Vec<u8>,
        peer_expires: u64,
        slot: u16,
        root: [u8; 32],
        province: Option<proto::ProvinceAt>,
    },
    /// Provinces (v138), à l'hôte d'un relais de province : `Response::ProvinceTask`,
    /// `ProvinceSeed`, `ProvinceLeased`, `ProvinceArchived`, `ProvinceStop` ; aux joueurs
    /// d'une province : `ProvinceMark`, `ProvinceConfirmed` (passés tels quels).
    Province(Response),
    /// Aux joueurs : provinces confiées à un relais de province, en vue.
    Provinces(Vec<proto::ProvinceInfo>),
    /// Hôte d'un relais de région : les relais prêts de sa région, et son époque si elle
    /// est souveraine.
    ShardPeers {
        region: [i32; 2],
        list: Vec<proto::ShardInfo>,
        sov: Option<proto::Sov>,
    },
    /// Hôte d'un relais de région : un lot d'une autre région à vérifier (surveillance
    /// mutuelle, voir `Response::Audit`).
    Audit {
        id: u64,
        room: u64,
        region: [i32; 2],
        epoch: u64,
        key: [u8; 32],
        root: [u8; 32],
        floor_t: u64,
        batch: crate::sovereign::Batch,
    },
    /// Hôte d'un relais de région : le monde `room` est servi ou en pause (à redire aux
    /// joueurs de ce relais).
    WorldBeat {
        room: u64,
        paused: bool,
    },
    /// Construction (v137) : voix d'un joueur, nommé par le relais qui la transmet.
    VoiceFrom {
        from: String,
        data: Vec<u8>,
    },
    /// Hôte principal d'une région souveraine : modifications signées par le relais du
    /// monde à la place de leurs auteurs.
    RootEdits {
        region: [i32; 2],
        edits: Vec<crate::sovereign::Edit>,
        certs: Vec<crate::sovereign::Cert>,
    },
    /// Héberger le relais de secours d'un monde (voir `Response::StandbyTask`).
    StandbyTask {
        room: u64,
        root: [u8; 32],
        info: crate::proto::StandbyInfo,
    },
    /// Hôte du relais de secours : ce qui change dans le monde (voir `Response::Replica`) ;
    /// (v466) et la version du dépôt d'où il repart (`Response::StandbyStored`).
    Replica(Response),
    /// Où est le relais de secours du monde (aucun : pas encore).
    Standby(Option<crate::proto::StandbyAt>),
    /// Gardien d'un monde : battement du relais du monde (voir `Response::Beat`).
    Beat {
        t: u64,
        committee: crate::guard::Committee,
        standby: Option<crate::proto::StandbyAt>,
        paused: bool,
    },
    /// Être témoin d'un monde (voir `Response::WitnessTask`).
    WitnessTask {
        room: u64,
        root: [u8; 32],
        cert: crate::sovereign::Cert,
    },
    /// Liste des gardiens plus récente, du relais de secours (témoin).
    Committee(crate::guard::Committee),
    /// Le relais du monde s'arrête proprement (relais de secours : reprendre ; `sig` : cet
    /// arrêt signé par lui).
    Released {
        room: u64,
        sig: Vec<u8>,
    },
    /// Le monde est en pause (le relais du monde n'entend plus assez de gardiens), ou
    /// repart.
    Paused(bool),
    /// La connexion ouverte au relais vient d'être perdue (suivie de `LoggedOut` et d'une
    /// erreur).
    Lost,
    /// (v165) Aller-retour mesuré avec ce relais (ms) : le ping montré dans la liste des
    /// joueurs (Tab).
    Rtt(u16),
    /// (v146) `Doze` accepté : la connexion au relais du monde est fermée, la partie continue
    /// par les relais des provinces.
    Dozed {
        room: u64,
    },
    /// Le monde est repris par son relais de secours (le relais du monde est tombé) : la
    /// partie continue là, `host` en est le propriétaire.
    TakenOver {
        room: u64,
        host: String,
    },
    /// Clé du compte, une fois connecté (pour signer ses modifications dans une région
    /// souveraine, ou ce qu'on y publie comme hôte principal).
    Identity(ed25519_dalek::SigningKey),
    /// Relais des régions du monde.
    Shards(Vec<proto::ShardInfo>),
    /// Billet pour les relais de région.
    ShardTicket {
        room: u64,
        pseudo: String,
        expires: u64,
        sig: Vec<u8>,
        cert: Option<crate::sovereign::Cert>,
        root: [u8; 32],
    },
    BackupIs(u64),
    Judge {
        conflict: u64,
        seq: u32,
        host_pos: [f32; 3],
        audit_pos: [f32; 3],
    },
    Voice {
        from: u64,
        data: Vec<u8>,
    },
    HostChanged(String),
    FromPeer {
        peer: u64,
        data: Vec<u8>,
    },
    FromHost(Vec<u8>),
    /// Voie rapide de la partie FPS en cours (`crate::fast`) : le bout par lequel envoyer
    /// (rien : voie fermée). Ce qui en arrive est remis comme le reste, par `FromHost` et
    /// `FromPeer`.
    Fast(Option<crate::fast::Endpoint>),
    /// (v333) Voie directe des voisins d'un monde de construction (`crate::fast::Near`) :
    /// de quoi envoyer nos positions rapides à nos plus proches voisins par TURN (rien :
    /// plus de route). Ce qui en arrive vient par `NearPos`.
    Near(Option<crate::fast::Near>),
    /// (v333) Une position venue directement d'un voisin (`peer` : son numéro sur ce
    /// relais).
    NearPos {
        peer: u64,
        data: Vec<u8>,
    },
    /// Garant vérificateur : copie d'une demande d'un joueur à l'hôte.
    Witness {
        peer: u64,
        data: Vec<u8>,
    },
}

/// (v345) Ce qu'un compte emporte en déménageant vers un relais officiel (`Cmd::MoveHome`) :
/// le secret de sa double authentification et ses appareils de confiance, tels que les garde
/// le relais de ce PC (`minelib_relay::export_account`), et les clés des relais officiels
/// (ceux du jeu : `minelib_p2p::official`), seuls à les recevoir. Le relais joint doit avoir
/// l'une d'elles (la connexion le vérifie) ; un autre relais ne reçoit rien.
#[derive(Clone, Debug)]
pub struct MoveHome {
    pub totp: Vec<u8>,
    pub devices: Vec<[u8; 32]>,
    pub official: Vec<[u8; 32]>,
    /// (v522) La clé du relais de ce PC (celui qui garde ce secret) : connecté à lui, ce jeu sait
    /// que c'est le secret de la double authentification du compte ici.
    pub relay: [u8; 32],
}

/// (v522) Le relais n'a pas la double authentification de ce compte (`ErrorCode::TotpElsewhere`) :
/// l'empreinte de son secret, d'après l'avis du compte au dépôt.
#[derive(Debug)]
struct DoubleAilleurs([u8; 32]);

impl std::fmt::Display for DoubleAilleurs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&error_text(ErrorCode::TotpElsewhere, ""))
    }
}

impl std::error::Error for DoubleAilleurs {}

pub struct Client {
    tx: Sender<Cmd>,
    rx: Receiver<Event>,
}

impl Client {
    /// Fil de fond pour le relais `addr` ; `pinned` : clé retenue au premier contact.
    pub fn spawn(addr: String, pinned: Option<[u8; 32]>) -> Self {
        Self::spawn_with(addr, pinned, None)
    }

    /// Comme `spawn`, mais l'adresse du relais (et sa clé) est trouvée par `resolve`, dans
    /// le fil du relais, au premier besoin (recherche dans le DHT, tunnel…).
    pub fn spawn_resolved(resolve: Resolver) -> Self {
        Self::spawn_with(String::new(), None, Some(resolve))
    }

    /// Deuxième connexion du compte, qui ne sert que de garant indépendant pendant que le
    /// joueur joue sa propre partie (même relais, même clé).
    pub fn spawn_garant(addr: String, pinned: [u8; 32]) -> Self {
        Self::spawn_inner(addr, Some(pinned), None, true)
    }

    /// Comme `spawn_garant`, l'adresse trouvée par `resolve` (relais d'un monde repris,
    /// joint par un tunnel iroh).
    pub fn spawn_garant_resolved(resolve: Resolver) -> Self {
        Self::spawn_inner(String::new(), None, Some(resolve), true)
    }

    /// (v320) Comme `spawn_resolved`, pour un lien avec le relais par des passeurs : un
    /// silence est attendu `SILENCE_PASSEURS` avant de tenir le relais pour perdu.
    pub fn spawn_by_passeurs(resolve: Resolver) -> Self {
        let c = Self::spawn_inner(String::new(), None, Some(resolve), false);
        c.send(Cmd::Patience(SILENCE_PASSEURS));
        c
    }

    fn spawn_with(addr: String, pinned: Option<[u8; 32]>, resolve: Option<Resolver>) -> Self {
        Self::spawn_inner(addr, pinned, resolve, false)
    }

    fn spawn_inner(
        addr: String,
        pinned: Option<[u8; 32]>,
        resolve: Option<Resolver>,
        garant: bool,
    ) -> Self {
        let (tx, cmd_rx) = channel::<Cmd>();
        let (ev_tx, rx) = channel::<Event>();
        std::thread::Builder::new()
            .name("relais".into())
            .spawn(move || {
                let mut w = Worker::new(addr, pinned, ev_tx);
                w.resolve = resolve;
                w.garant = garant;
                w.run(cmd_rx)
            })
            .expect("fil du relais");
        Self { tx, rx }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    /// (v425) De quoi envoyer des commandes à ce fil depuis un autre fil (la connexion
    /// automatique, qui attend l'empreinte du PC sans faire attendre les images).
    pub fn sender(&self) -> Sender<Cmd> {
        self.tx.clone()
    }

    pub fn poll(&self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}

/// Marque d'une erreur de connexion au relais (pas d'une réponse du relais).
#[derive(Debug)]
struct Offline;

impl std::fmt::Display for Offline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("pas de connexion au relais")
    }
}

/// (Propriétaire) Envoie un acte du propriétaire au relais `addr` (de clé `relay`) par une
/// connexion à part, où aucun compte ne se connecte (le bonjour est celui d'un relais) : le
/// relais voit d'où vient la connexion, pas quel compte l'envoie. Rend l'événement de ce
/// qu'il a fait.
fn owner_act(addr: &str, relay: [u8; 32], key: &ed25519_dalek::SigningKey, act: OwnerCmd) -> Result<Event> {
    use crate::depot as d;
    use ed25519_dalek::Signer;
    let (mut chan, got) = Channel::connect(addr, Duration::from_secs(6))?;
    if got != relay {
        return Err(anyhow!("clé du relais inattendue"));
    }
    let mut ask = |req: &Request| -> Result<Response> {
        chan.send(req)?;
        chan.recv::<Response>()
    };
    match ask(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })? {
        Response::Hello { .. } => {}
        r => return Err(anyhow!("réponse inattendue : {r:?}")),
    }
    let me = key.verifying_key().to_bytes();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut total = 0;
    let what = match &act {
        OwnerCmd::Certify { sig, on } => proto::OwnerWhat::Certify { sig: *sig, on: *on },
        OwnerCmd::PasseurInvite { uses } => proto::OwnerWhat::PasseurInvite { uses: *uses },
        OwnerCmd::PasseurList => proto::OwnerWhat::PasseurList,
        OwnerCmd::PasseurRemove { pseudo } => proto::OwnerWhat::PasseurRemove { pseudo: pseudo.clone() },
        OwnerCmd::Delegate { pseudo, on } => {
            let pk = match ask(&Request::Whois { pseudo: pseudo.clone() })? {
                Response::Whois { pubkey: Some(k) } => k,
                Response::Whois { pubkey: None } => return Err(anyhow!("Joueur « {pseudo} » inconnu de ce relais.")),
                r => return Err(anyhow!("réponse inattendue : {r:?}")),
            };
            // La liste d'avant, telle que signée par cette clé (la plus récente).
            let (adresse, cle) = (d::adresse(d::DROITS, &me), d::cle(d::DROITS, &me));
            let mut liste: Vec<([u8; 32], String)> = Vec::new();
            let mut serie = 0;
            if let Response::Depot { evenements } = ask(&Request::DepotGet { adresse })? {
                for e in &evenements {
                    let Ok(ev) = serde_json::from_str::<crate::nostr::Event>(e) else { continue };
                    let Some(f) = d::colis(&ev).and_then(|c| d::ouvrir(&cle, &c.scelle).ok()) else { continue };
                    if f.auteur == me && f.genre == d::DROITS && f.serie > serie {
                        if let Ok(l) = postcard::from_bytes(&f.corps) {
                            liste = l;
                            serie = f.serie;
                        }
                    }
                }
            }
            liste.retain(|(k, _)| *k != pk);
            if *on {
                if liste.len() >= 64 {
                    return Err(anyhow!("Déjà 64 joueurs ont ce droit : retires-en un d'abord."));
                }
                liste.push((pk, pseudo.clone()));
            }
            total = liste.len();
            let serie = now.max(serie + 1);
            let expire = serie + d::VIE_MAX_S;
            let scelle = d::sceller(&cle, key, d::DROITS, serie, expire, postcard::to_allocvec(&liste)?)
                .ok_or_else(|| anyhow!("liste trop grande pour le dépôt"))?;
            let ev = d::evenement(&d::cle_nostr(d::DROITS, &key.to_bytes()), &adresse, &scelle, serie, expire);
            proto::OwnerWhat::Depot { evenement: serde_json::to_string(&ev)? }
        }
    };
    use rand::RngCore;
    let mut nonce = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let acte = postcard::to_allocvec(&proto::OwnerAct { relay, when: now, nonce, what })?;
    let sig = key.sign(&proto::owner_signed(&acte)).to_bytes().to_vec();
    match (act, ask(&Request::Owner { key: me, acte, sig })?) {
        (OwnerCmd::Certify { sig, on }, Response::Done) => {
            // (v442) Et dans la liste des cartes certifiées signée par cette clé, au dépôt
            // (`depot::CERTIFS`) : tous les relais la lisent. Un second acte, à sa place à
            // elle ; s'il échoue, la carte reste certifiée sur ce relais.
            let (adresse, cle) = (d::adresse(d::CERTIFS, &me), d::cle(d::CERTIFS, &me));
            let avant = match ask(&Request::DepotGet { adresse }) {
                Ok(Response::Depot { evenements }) => d::certifs_lues(&me, now, evenements.iter().map(String::as_str)),
                _ => None,
            };
            let (serie, mut liste) = avant.unwrap_or_default();
            liste.retain(|(s, _)| *s != sig);
            if on {
                liste.push((sig, String::new()));
            }
            if liste.len() > d::CERTIFS_MAX {
                let trop = liste.len() - d::CERTIFS_MAX;
                liste.drain(..trop);
            }
            let serie = now.max(serie + 1);
            let expire = serie + d::VIE_MAX_S;
            let pose = (|| -> Result<Response> {
                let scelle = d::sceller(&cle, key, d::CERTIFS, serie, expire, postcard::to_allocvec(&liste)?)
                    .ok_or_else(|| anyhow!("liste trop grande pour le dépôt"))?;
                let ev = d::evenement(&d::cle_nostr(d::CERTIFS, &key.to_bytes()), &adresse, &scelle, serie, expire);
                let mut nonce = [0u8; 16];
                rand::rngs::OsRng.fill_bytes(&mut nonce);
                let what = proto::OwnerWhat::Depot { evenement: serde_json::to_string(&ev)? };
                let acte = postcard::to_allocvec(&proto::OwnerAct { relay, when: now, nonce, what })?;
                let sig = key.sign(&proto::owner_signed(&acte)).to_bytes().to_vec();
                ask(&Request::Owner { key: me, acte, sig })
            })();
            match pose {
                Ok(Response::Done) => {}
                Ok(r) => log::warn!("cartes certifiées : liste signée du propriétaire pas rangée au dépôt ({r:?})"),
                Err(e) => log::warn!("cartes certifiées : liste signée du propriétaire pas rangée au dépôt ({e:#})"),
            }
            Ok(Event::MapCertified { sig, on })
        }
        (OwnerCmd::Delegate { pseudo, on }, Response::Done) => Ok(Event::CertifPlayer { pseudo, on, total }),
        (_, Response::ServerAdmin { text }) => Ok(Event::ServerAdmin(text)),
        (_, Response::Error { code, message }) => Err(anyhow!(error_text(code, &message))),
        (_, r) => Err(anyhow!("réponse inattendue : {r:?}")),
    }
}

/// Demande au relais `addr` (clé `key`) si `pseudo` y a un compte : sa clé publique.
pub fn whois(addr: &str, key: [u8; 32], pseudo: &str) -> Result<Option<[u8; 32]>> {
    let (mut chan, got) = Channel::connect(addr, Duration::from_secs(4))?;
    if got != key {
        return Err(anyhow!("clé du relais inattendue"));
    }
    chan.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })?;
    match chan.recv::<Response>()? {
        Response::Hello { .. } => {}
        r => return Err(anyhow!("réponse inattendue : {r:?}")),
    }
    chan.send(&Request::Whois {
        pseudo: pseudo.to_string(),
    })?;
    match chan.recv::<Response>()? {
        Response::Whois { pubkey } => Ok(pubkey),
        r => Err(anyhow!("réponse inattendue : {r:?}")),
    }
}

/// (v446) Demande au relais `addr` (clé `key`) si sa partie FPS `room` attend toujours des
/// joueurs sur la carte `map_sig` (`Request::WaitingRoom`) : son état, ou rien.
pub fn waiting_room(addr: &str, key: [u8; 32], room: u64, map_sig: [u8; 32]) -> Result<Option<proto::Waiting>> {
    const WAIT: Duration = Duration::from_secs(5);
    let (mut chan, got) = Channel::connect(addr, Duration::from_secs(4))?;
    if got != key {
        return Err(anyhow!("clé du relais inattendue"));
    }
    chan.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::Hello { .. }) => {}
        Some(r) => return Err(anyhow!("réponse inattendue : {r:?}")),
        None => return Err(anyhow!("pas de réponse du relais")),
    }
    chan.send(&Request::WaitingRoom { room, map_sig })?;
    // (Le relais dit aussi son niveau après le bonjour : pas ce qu'on attend.)
    let end = std::time::Instant::now() + WAIT;
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        match chan.recv_timeout::<Response>(left)? {
            Some(Response::WaitingRoom { state }) => return Ok(state),
            Some(Response::Error { code, message }) => return Err(anyhow!(error_text(code, &message))),
            Some(_) => {}
            None => return Err(anyhow!("pas de réponse du relais")),
        }
    }
}

/// Demande au relais `addr` (clé `key`) ses parties ouvertes (voir
/// `Request::PeerServers`).
pub fn peer_servers(addr: &str, key: [u8; 32], kind: u8) -> Result<Vec<proto::ServerEntry>> {
    // (v427) Chaque réponse a son délai : un relais qui se tait ne retient plus la liste des
    // autres (avant, on l'attendait sans fin).
    const WAIT: Duration = Duration::from_secs(6);
    let (mut chan, got) = Channel::connect(addr, Duration::from_secs(4))?;
    if got != key {
        return Err(anyhow!("clé du relais inattendue"));
    }
    chan.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::Hello { .. }) => {}
        Some(r) => return Err(anyhow!("réponse inattendue : {r:?}")),
        None => return Err(anyhow!("pas de réponse du relais")),
    }
    chan.send(&Request::PeerServers { kind })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::Servers { list }) => Ok(list),
        Some(r) => Err(anyhow!("réponse inattendue : {r:?}")),
        None => Err(anyhow!("pas de réponse du relais")),
    }
}

/// (v434) Entre relais : les parties ou mondes à liste d'invités du relais `addr` (clé `key`)
/// où `pseudo` peut entrer, avec sa preuve (`proto::invite_proof`, signée par la clé du compte).
/// Une connexion à elle seule : un relais d'avant la ferme.
pub fn peer_guest_servers(
    addr: &str,
    key: [u8; 32],
    kind: u8,
    pseudo: &str,
    at: u64,
    sig: &[u8],
) -> Result<Vec<proto::ServerEntry>> {
    const WAIT: Duration = Duration::from_secs(8);
    let (mut chan, got) = Channel::connect(addr, Duration::from_secs(4))?;
    if got != key {
        return Err(anyhow!("clé du relais inattendue"));
    }
    chan.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::Hello { .. }) => {}
        Some(r) => return Err(anyhow!("réponse inattendue : {r:?}")),
        None => return Err(anyhow!("pas de réponse du relais")),
    }
    chan.send(&Request::PeerGuestServers {
        kind,
        pseudo: pseudo.to_string(),
        at,
        sig: sig.to_vec(),
    })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::GuestServers { list }) => Ok(list),
        Some(r) => Err(anyhow!("réponse inattendue : {r:?}")),
        None => Err(anyhow!("pas de réponse du relais")),
    }
}

/// (v432) Entre relais : la clé (Ed25519) avec laquelle le relais `addr` (clé de canal `key`)
/// signe les copies de ses mondes au dépôt (`Request::RelaySign`). Une connexion à elle seule :
/// un relais d'avant la ferme.
pub fn relay_sign(addr: &str, key: [u8; 32]) -> Result<[u8; 32]> {
    const WAIT: Duration = Duration::from_secs(6);
    let (mut chan, got) = Channel::connect(addr, Duration::from_secs(4))?;
    if got != key {
        return Err(anyhow!("clé du relais inattendue"));
    }
    chan.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::Hello { .. }) => {}
        Some(r) => return Err(anyhow!("réponse inattendue : {r:?}")),
        None => return Err(anyhow!("pas de réponse du relais")),
    }
    chan.send(&Request::RelaySign)?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::RelaySign { key }) => Ok(key),
        Some(r) => Err(anyhow!("réponse inattendue : {r:?}")),
        None => Err(anyhow!("pas de réponse du relais")),
    }
}

/// (v525) L'échange des clés de signature avec le relais `addr` (clé de canal `key`), au nom du
/// relais de cet appareil : sa clé de canal privée `noise_private` signe la poignée de main
/// (`Channel::connect_as`), sa clé de signature `sign` part (`Request::RelaySignSwap`), et la
/// clé de signature du relais appelé revient. Une connexion à elle seule ; un relais d'avant ne
/// répond pas (erreur : rien n'est appris d'un côté comme de l'autre).
pub fn relay_sign_swap(
    addr: &str,
    key: [u8; 32],
    noise_private: &[u8; 32],
    sign: [u8; 32],
) -> Result<[u8; 32]> {
    const WAIT: Duration = Duration::from_secs(6);
    let (mut chan, got) = Channel::connect_as(addr, Duration::from_secs(4), noise_private)?;
    if got != key {
        return Err(anyhow!("clé du relais inattendue"));
    }
    chan.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: format!("relais minelib {}", env!("CARGO_PKG_VERSION")),
    })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::Hello { .. }) => {}
        Some(r) => return Err(anyhow!("réponse inattendue : {r:?}")),
        None => return Err(anyhow!("pas de réponse du relais")),
    }
    chan.send(&Request::RelaySignSwap { sign })?;
    match chan.recv_timeout::<Response>(WAIT)? {
        Some(Response::RelaySign { key }) => Ok(key),
        Some(Response::Error { message, .. }) => Err(anyhow!("{message}")),
        Some(r) => Err(anyhow!("réponse inattendue : {r:?}")),
        None => Err(anyhow!("pas de réponse du relais")),
    }
}

/// (v314) Le relais est-il muet ? `quiet` : temps depuis son dernier message ; `pinged` : un
/// ping est parti depuis ; `ping_age` : il y a combien de temps.
#[cfg(test)]
fn silent(quiet: Duration, pinged: bool, ping_age: Duration) -> bool {
    silent_after(SILENCE_MAX, quiet, pinged, ping_age)
}

/// (v320) Même règle, au bout de `limit` (lien par des passeurs : `SILENCE_PASSEURS`).
fn silent_after(limit: Duration, quiet: Duration, pinged: bool, ping_age: Duration) -> bool {
    quiet > limit && pinged && ping_age > SILENCE_PING
}

/// (v320) Lien avec le relais par des passeurs : si ses deux chaînes se taisent à la fois
/// (deux passeurs perdus d'un coup), iroh le fait passer par ses serveurs au bout de 15 s.
/// Le jeu l'attend, plutôt que de tenir le relais pour perdu à 10 s (et de quitter le
/// monde où l'on est).
const SILENCE_PASSEURS: Duration = Duration::from_secs(20);

/// (v314) Sonde un relais : sa clé, et s'il parle le même protocole que ce jeu (il répond
/// à son bonjour). Le jeu s'en sert pour choisir son relais : après une mise à jour qui
/// change le protocole, un relais resté dans l'ancienne version (ou déjà passé à la
/// nouvelle) est écarté au lieu de laisser le joueur devant « version incompatible ».
pub fn probe(addr: &str, wait: Duration) -> Result<([u8; 32], bool)> {
    probe_as(addr, wait, proto::PROTOCOL)
}

/// (Essais : le bonjour d'un jeu d'un autre protocole.)
#[doc(hidden)]
pub fn probe_as(addr: &str, wait: Duration, protocol: u32) -> Result<([u8; 32], bool)> {
    let (mut chan, key) = Channel::connect(addr, wait)?;
    chan.send(&Request::Hello {
        protocol,
        client: format!(
            "minelib-sonde {} v{}",
            env!("CARGO_PKG_VERSION"),
            GAME_VERSION.load(std::sync::atomic::Ordering::Relaxed)
        ),
    })?;
    let same = matches!(
        chan.recv_timeout::<Response>(wait)?,
        Some(Response::Hello { .. })
    );
    Ok((key, same))
}

pub fn error_text(code: ErrorCode, message: &str) -> String {
    let base = match code {
        ErrorCode::Protocol => "Version du jeu incompatible avec le relais.",
        ErrorCode::BadPseudo => "Pseudo invalide : 3 à 16 lettres, chiffres ou _.",
        ErrorCode::BadPassword => "Mot de passe trop court (8 caractères minimum).",
        ErrorCode::PseudoTaken => "Ce pseudo est déjà pris.",
        ErrorCode::BadProofOfWork => "Inscription refusée (preuve de travail).",
        ErrorCode::WrongCredentials => "Pseudo ou mot de passe incorrect.",
        ErrorCode::WrongTotp => "Code de double authentification incorrect.",
        ErrorCode::TooManyAttempts => "Trop d'essais.",
        ErrorCode::NotLoggedIn => "Session expirée : reconnecte-toi.",
        ErrorCode::Banned => "Banni :",
        ErrorCode::Internal => "Erreur du relais.",
        ErrorCode::Refused => "",
        // (v522) Le message est une empreinte, pas une phrase : il n'est pas montré.
        ErrorCode::TotpElsewhere => {
            return "Ce compte a la double authentification, et ce relais ne l'a pas encore : \
                    connecte-toi une fois depuis un appareil où le compte est déjà ouvert (il la \
                    lui donnera avec un code), ou sur un relais qui l'a déjà."
                .into()
        }
    };
    if message.is_empty() || base.is_empty() {
        format!("{base}{message}")
    } else {
        format!("{base} {message}")
    }
}

/// (v522) L'avis de double authentification `a` d'un compte (clé `id`), signé par lui, de version
/// `serie` : un événement en JSON, à ranger sans être connecté (`Request::DoubleAvis`).
fn double_evenement(id: &ed25519_dalek::SigningKey, a: &crate::depot::Double, serie: u64) -> Option<String> {
    use crate::depot as d;
    let pk = id.verifying_key().to_bytes();
    let adresse = d::adresse(d::DOUBLE, &pk);
    let expire = serie + d::VIE_MAX_S;
    let scelle = d::sceller(&d::cle(d::DOUBLE, &pk), id, d::DOUBLE, serie, expire, postcard::to_allocvec(a).ok()?)?;
    let ev = d::evenement(&d::cle_nostr(d::DOUBLE, &id.to_bytes()), &adresse, &scelle, serie, expire);
    serde_json::to_string(&ev).ok()
}

/// Trouve l'adresse du relais (et sa clé à retenir).
pub type Resolver = Box<dyn FnMut() -> Result<(String, Option<[u8; 32]>)> + Send>;

struct Worker {
    resolve: Option<Resolver>,
    addr: String,
    pinned: Option<[u8; 32]>,
    out: Sender<Event>,
    chan: Option<Channel>,
    /// (v344) Requêtes restées sans réponse dans le délai (`request`), la plus ancienne
    /// d'abord, et depuis quand : le relais répond à chacune, dans l'ordre, même en retard.
    /// Ces réponses-là sont mises de côté (`late_reply`) : avant, chacune devenait la réponse
    /// de la requête suivante, et tout restait décalé (26 novembre, 02:58 : un /tp recevait
    /// le skin de « pnj4002 », la requête d'après la réponse du /tp).
    late: std::collections::VecDeque<Instant>,
    /// (v344) Un message illisible du relais a déjà été noté au journal (une fois suffit).
    unreadable_said: bool,
    pow_bits: u8,
    /// (v344) Nom du relais (son bonjour), pour le dire au joueur.
    relay_name: String,
    /// (v345) Déménagement demandé pour la prochaine connexion (`Cmd::MoveHome`).
    move_home: Option<MoveHome>,
    /// (v345) Relais officiels qui n'ont pas su le faire (version d'avant) : plus essayé.
    no_move: Vec<[u8; 32]>,
    /// (v345) Le compte de la dernière connexion a-t-il la 2FA sur ce relais (`Welcome`) ?
    welcome_totp: Option<bool>,
    /// (v522) Le secret de la double authentification du compte, quand ce jeu le connaît (le
    /// relais de ce PC l'a, il vient d'être apporté ou activé) : rangé au dépôt avec son avis à
    /// la connexion (`double_range`).
    double_connu: Option<Vec<u8>>,
    /// (v522) Le secret qu'un relais vient de donner pour l'activer (`TotpBegin`), en attendant
    /// sa confirmation.
    totp_nouveau: Option<Vec<u8>>,
    /// (v522) L'avis déjà rangé au dépôt pendant ce lancement (allumée, empreinte) : une fois.
    double_fait: Option<(bool, [u8; 32])>,
    /// (v522) Après un compte retrouvé par sa clé de secours : l'avis « retirée » est à ranger à
    /// la connexion.
    double_off: bool,
    /// Pseudo de la session ouverte.
    pseudo: String,
    /// Clé du relais connecté (sel de l'empreinte matérielle).
    relay_pub: [u8; 32],
    /// Connexion de garant (deuxième connexion du compte pendant qu'il joue).
    garant: bool,
    /// (v320) Silence complet du relais au-delà duquel on le tient pour perdu.
    patience: Duration,
    /// (v320) Passeur sans joueur : adresse publique et port UDP (voir `Cmd::PasseurAt`).
    passeur_at: Option<(Option<std::net::Ipv4Addr>, u16)>,
    /// Voie rapide de la partie FPS en cours : sens de ce qu'on envoie, et le bout.
    fast: Option<(u8, crate::fast::Endpoint)>,
    /// Ce jeu sert de passeur aux parties des autres (tant qu'il s'annonce garant) : le
    /// passeur, les sondes du relais qu'il reçoit, et la réponse attendue de la box à qui
    /// l'ouverture de son port a été demandée.
    passeur: Option<Passeur>,
    /// (v304) Le relais connecté a des passeurs vérifiés (`Response::PasseursKnown`).
    relay_passeurs: bool,
    /// (v307) Le relais connecté reçoit les journaux réseau (`Response::NetLogWanted`),
    /// et dernier envoi.
    relay_logs: bool,
    logs_at: Instant,
    /// (v352) Ce que sait faire le relais connecté (`Response::RelayLevel`, 0 : rien dit).
    relay_level: u32,
    /// (v505) La famille de ce jeu pour le FPS en ligne (`Cmd::Famille` ; 0 : pas encore dite).
    famille: u8,
    /// (Dépôt) Clé du compte connecté : elle signe ce qu'il range au dépôt. Et la dernière
    /// série donnée, par genre (toujours plus grande que la précédente).
    identity: Option<ed25519_dalek::SigningKey>,
    depot_serie: [u64; 16],
    /// (Dépôt) Un compte est connecté sur cette connexion.
    logged: bool,
    /// (v352) Retour des cartes prises en tâche de fond (`Cmd::MapFetched`), et les cartes
    /// en cours. (Un canal à part : ce fil s'arrête quand le jeu lâche le sien.)
    maps_back: (Sender<Cmd>, Receiver<Cmd>),
    map_jobs: std::collections::HashSet<[u8; 32]>,
    /// (v301) Dernière demande de tunnel (`crate::fast::tunnel_want`) déjà envoyée.
    tunnel_seen: u64,
    /// (v329) Dernières adresses TURN dites à ce relais (`crate::fast::turn_addrs`).
    turn_seen: u64,
    /// (v333) Voie directe des voisins donnée par ce relais ; ce qu'on lui a dit de notre
    /// lien (par TURN ou non), et quand on l'a regardé.
    near: Option<crate::fast::Near>,
    link_turn: Option<bool>,
    link_at: Instant,
    /// (v425) Moment où la connexion au compte a été demandée (`Cmd::Login`) : sa durée au
    /// journal quand le relais l'accepte.
    login_at: Option<Instant>,
    /// (v425) Relais en train d'être joint d'avance (`Cmd::Warm`).
    warming: bool,
}

/// Passeur tenu par une connexion au relais. Il est gardé quand le jeu cesse de s'annoncer
/// (même port, même redirection sur la box à la prochaine annonce) ; il ne porte alors rien.
struct Passeur {
    p: crate::fast::Passeur,
    probes: Receiver<u64>,
    /// Annoncé au relais en ce moment.
    on: bool,
    /// Réponse attendue de la box, puis l'adresse qu'elle a donnée.
    mapped: Option<Receiver<Option<std::net::SocketAddrV4>>>,
    external: Option<std::net::SocketAddrV4>,
    /// Dernière sonde du relais reçue (ou dernière annonce) : sans sonde depuis
    /// `PASSEUR_SILENCE`, le relais ne nous joint plus, on se réannonce.
    heard: Instant,
    /// (v307) Dernier relevé au journal, et ce qu'il avait porté et refusé jusque-là.
    logged: (Instant, u64, u64),
}

/// Le relais sonde ses passeurs toutes les 30 s : après ce temps sans aucune sonde, il ne
/// nous joint plus (adresse changée, port refermé par la box). On redemande le port à la box
/// et on se réannonce.
const PASSEUR_SILENCE: Duration = Duration::from_secs(75);
/// (v333) Le chemin de notre lien avec le relais (par TURN ou non) est regardé à ce rythme.
const LINK_EVERY: Duration = Duration::from_secs(2);

/// Demande à la box d'ouvrir `port`, dans un fil à part (elle peut mettre plusieurs
/// secondes à répondre).
fn ask_box(port: u16) -> Receiver<Option<std::net::SocketAddrV4>> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("passeur (box)".into())
        .spawn(move || {
            let _ = tx.send(crate::fast::map_port(port));
        });
    rx
}

impl Worker {
    fn new(addr: String, pinned: Option<[u8; 32]>, out: Sender<Event>) -> Self {
        Self {
            resolve: None,
            addr,
            pinned,
            out,
            chan: None,
            late: std::collections::VecDeque::new(),
            unreadable_said: false,
            pow_bits: 20,
            relay_name: String::new(),
            move_home: None,
            no_move: Vec::new(),
            welcome_totp: None,
            double_connu: None,
            totp_nouveau: None,
            double_fait: None,
            double_off: false,
            pseudo: String::new(),
            relay_pub: [0; 32],
            garant: false,
            patience: SILENCE_MAX,
            passeur_at: None,
            fast: None,
            passeur: None,
            relay_passeurs: false,
            relay_logs: false,
            relay_level: 0,
            famille: 0,
            identity: None,
            depot_serie: [0; 16],
            logged: false,
            maps_back: channel(),
            map_jobs: std::collections::HashSet::new(),
            // (Le premier envoi n'attend pas.)
            logs_at: Instant::now()
                .checked_sub(Duration::from_secs(10))
                .unwrap_or_else(Instant::now),
            // (Les demandes d'avant cette connexion ne la regardent pas.)
            tunnel_seen: crate::fast::tunnel_wants(u64::MAX, "").1,
            turn_seen: 0,
            near: None,
            link_turn: None,
            link_at: Instant::now(),
            login_at: None,
            warming: false,
        }
    }

    /// Voie rapide : routes données par le relais (aucune : voie fermée). Les messages
    /// qui en arrivent sont remis au jeu comme ceux du relais.
    fn set_fast(&mut self, dir: u8, ways: Vec<crate::fast::Way>) {
        use crate::fast::{Endpoint, TO_HOST};
        if ways.iter().all(|w| w.vias.is_empty() && w.turn.is_none()) {
            self.close_fast();
            return;
        }
        let end = match &self.fast {
            Some((d, e)) if *d == dir => e.clone(),
            _ => {
                self.close_fast();
                let out = self.out.clone();
                let made = Endpoint::start(
                    dir,
                    Box::new(move |peer, data| {
                        // (v485) Seulement ce que cette voie porte (`game::quick_ok`) : une
                        // demande (tir, achat…) ne passe que par le relais, qui la montre au
                        // garant caché de la partie.
                        if !crate::game::quick_ok(dir == TO_HOST, &data) {
                            return;
                        }
                        let _ = out.send(if dir == TO_HOST {
                            Event::FromHost(data)
                        } else {
                            Event::FromPeer { peer, data }
                        });
                    }),
                );
                match made {
                    Ok(e) => e,
                    Err(e) => {
                        log::warn!("voie rapide : {e}");
                        return;
                    }
                }
            }
        };
        let turned = ways.iter().filter(|w| w.turn.is_some()).count();
        log::info!(
            "voie rapide : {} route(s), {turned} avec un chemin par TURN",
            ways.len()
        );
        end.set_ways(ways);
        self.fast = Some((dir, end.clone()));
        self.emit(Event::Fast(Some(end)));
    }

    fn close_fast(&mut self) {
        if let Some((_, e)) = self.fast.take() {
            e.close();
            self.emit(Event::Fast(None));
        }
    }

    /// (v333) Route de la voie directe vers le voisin `peer` (rien : reprise).
    fn set_near(&mut self, peer: u64, way: Option<(crate::fast::Way, u8, bool)>) {
        if way.is_none() && self.near.is_none() {
            return;
        }
        if self.near.is_none() {
            let out = self.out.clone();
            match crate::fast::Near::start(Box::new(move |peer, data| {
                let _ = out.send(Event::NearPos { peer, data });
            })) {
                Ok(n) => {
                    self.near = Some(n.clone());
                    self.emit(Event::Near(Some(n)));
                }
                Err(e) => {
                    log::warn!("voie directe des voisins : {e}");
                    return;
                }
            }
        }
        let Some(n) = &self.near else { return };
        n.set(peer, way);
        if n.peers() == 0 {
            self.close_near();
        }
    }

    fn close_near(&mut self) {
        if let Some(n) = self.near.take() {
            n.close();
            self.emit(Event::Near(None));
        }
    }

    /// Ce jeu s'annonce (ou non) comme passeur : son port UDP est dit au relais tout de
    /// suite, puis l'adresse que la box lui donne si elle ouvre le port (demandé dans un
    /// fil à part : elle peut mettre plusieurs secondes à répondre).
    fn set_passeur(&mut self, on: bool) -> anyhow::Result<()> {
        if !on {
            if let Some(ps) = self.passeur.as_mut().filter(|ps| ps.on) {
                ps.on = false;
                ps.p.clear();
                self.oneway(&Request::PasseurOff)?;
            }
            return Ok(());
        }
        if self.passeur.as_ref().is_some_and(|ps| ps.on) {
            return Ok(());
        }
        if self.passeur.is_none() {
            let (tx, probes) = channel();
            // (v320) Passeur sans joueur : le port voulu, et son adresse publique, connue
            // (serveur) : pas de box à interroger.
            let (ip, port) = self.passeur_at.unwrap_or((None, 0));
            let started = if port != 0 {
                crate::fast::Passeur::start(port, tx)
            } else {
                crate::fast::Passeur::start_any(tx)
            };
            let p = match started {
                Ok(p) => p,
                Err(e) => {
                    log::warn!("passeur : {e}");
                    return Ok(());
                }
            };
            let fixed = ip.map(|ip| std::net::SocketAddrV4::new(ip, p.port()));
            crate::fast::set_own_passeur(p.port(), fixed);
            let mapped = if fixed.is_some() {
                None
            } else {
                Some(ask_box(p.port()))
            };
            self.passeur = Some(Passeur {
                p,
                probes,
                on: false,
                mapped,
                external: fixed,
                heard: Instant::now(),
                logged: (Instant::now(), 0, 0),
            });
        }
        let Some(ps) = self.passeur.as_mut() else {
            return Ok(());
        };
        ps.on = true;
        ps.heard = Instant::now();
        let (port, external) = (ps.p.port(), ps.external);
        self.oneway(&Request::PasseurOffer {
            port,
            external: None,
        })?;
        // (Déjà ouvert par la box lors d'une annonce précédente.)
        if let Some(a) = external {
            self.oneway(&Request::PasseurOffer {
                port,
                external: Some((a.ip().octets(), a.port())),
            })?;
        }
        Ok(())
    }

    /// (v301) Tunnels iroh : les routes que le nœud du jeu demande partent à ce relais
    /// (seul celui du monde y répond, s'il a des passeurs).
    fn tend_tunnels(&mut self) {
        if self.chan.is_none() {
            self.relay_passeurs = false;
            self.relay_logs = false;
            self.relay_level = 0;
            // (v333) Ses routes de voie directe ne valaient que pour cette connexion.
            self.close_near();
            self.link_turn = None;
        }
        // (v333) Notre lien avec ce relais passe-t-il par TURN ? Dit à chaque connexion et
        // quand cela change (regardé toutes les deux secondes). Relais joint sans tunnel de
        // ce jeu (réseau local, cette machine) : rien n'est dit, le relais compte que non.
        if self.chan.is_some() && !self.pseudo.is_empty() && self.link_at.elapsed() >= LINK_EVERY {
            self.link_at = Instant::now();
            if let Some(on) = crate::fast::link_on_turn(&self.addr) {
                if self.link_turn != Some(on) && self.oneway(&Request::LinkTurn { on }).is_ok() {
                    self.link_turn = Some(on);
                }
            }
        }
        // (v307) Journal réseau partagé : quelques lignes toutes les 10 s, au relais qui
        // les demande.
        if self.relay_logs
            && !self.pseudo.is_empty()
            && self.logs_at.elapsed() >= Duration::from_secs(10)
        {
            self.logs_at = Instant::now();
            let lines = crate::netlog::take(20);
            if !lines.is_empty() {
                let _ = self.oneway(&Request::NetLog { lines });
            }
        }
        if self.relay_passeurs {
            crate::fast::note_passeurs();
        }
        let (nodes, last) = crate::fast::tunnel_wants(self.tunnel_seen, &self.pseudo);
        self.tunnel_seen = last;
        if self.pseudo.is_empty() {
            return;
        }
        let v4 = |a: std::net::SocketAddrV4| (a.ip().octets(), a.port());
        for ask in nodes {
            let req = match ask {
                crate::fast::TunnelAsk::Want(node, turn) => Request::TunnelWant {
                    node,
                    turn: turn.map(v4),
                },
                crate::fast::TunnelAsk::Bad(route) => Request::TunnelBad { route },
            };
            if self.oneway(&req).is_err() {
                return;
            }
        }
        // (v329) Nos adresses chez un serveur TURN : quand elles changent, et à chaque
        // connexion (le relais les oublie avec elle).
        if self.chan.is_none() {
            self.turn_seen = 0;
        } else if let Some((version, all)) = crate::fast::turn_addrs(self.turn_seen) {
            for (node, a) in all {
                let req = Request::TurnAt {
                    node,
                    turn: a.map(v4),
                };
                if self.oneway(&req).is_err() {
                    return;
                }
            }
            self.turn_seen = version;
        }
    }

    /// Entretien du passeur : la box a répondu, une sonde du relais est arrivée.
    fn tend_passeur(&mut self) {
        let Some(ps) = self.passeur.as_mut() else {
            return;
        };
        // (v307) Une ligne par minute quand il a servi, ou quand on lui a envoyé des
        // paquets qu'il a refusés (route inconnue, sceau faux, débit dépassé) : un port
        // arrosé se voit là.
        if ps.logged.0.elapsed() >= Duration::from_secs(60) {
            let (carried, refused) = (ps.p.carried(), ps.p.refused());
            let (dc, dr) = (carried - ps.logged.1, refused - ps.logged.2);
            ps.logged = (Instant::now(), carried, refused);
            if dc > 0 || dr > 0 {
                log::info!(
                    "passeur (60 s) : {dc} paquets portés, {dr} refusés, {} routes",
                    ps.p.routes()
                );
            }
        }
        let mut offers = Vec::new();
        if let Some(rx) = &ps.mapped {
            match rx.try_recv() {
                Ok(ext) => {
                    ps.mapped = None;
                    if let Some(a) = ext {
                        log::info!("passeur : la box a ouvert le port {}", a.port());
                        ps.external = Some(a);
                        crate::fast::set_own_passeur(ps.p.port(), Some(a));
                        if ps.on {
                            offers.push(Request::PasseurOffer {
                                port: ps.p.port(),
                                external: Some((a.ip().octets(), a.port())),
                            });
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => ps.mapped = None,
            }
        }
        while let Ok(nonce) = ps.probes.try_recv() {
            ps.heard = Instant::now();
            crate::fast::note_probed();
            if ps.on {
                offers.push(Request::PasseurEcho { nonce });
            }
        }
        // Plus aucune sonde : le relais ne nous joint plus. On se réannonce, et on
        // redemande à la box où elle en est.
        if ps.on && ps.heard.elapsed() >= PASSEUR_SILENCE {
            ps.heard = Instant::now();
            let port = ps.p.port();
            offers.push(Request::PasseurOffer {
                port,
                external: None,
            });
            if let Some(a) = ps.external {
                offers.push(Request::PasseurOffer {
                    port,
                    external: Some((a.ip().octets(), a.port())),
                });
            }
            if ps.mapped.is_none() {
                ps.mapped = Some(ask_box(port));
            }
        }
        if let Some(c) = self.chan.as_mut() {
            for r in &offers {
                let _ = c.send(r);
            }
        }
    }

    fn emit(&self, e: Event) {
        // (v425) Relais joint d'avance (`Cmd::Warm`) : pas d'étape à afficher, le jeu n'a
        // rien demandé (sinon elle resterait affichée si aucune connexion ne suivait).
        if self.warming && matches!(e, Event::Progress(_)) {
            return;
        }
        let _ = self.out.send(e);
    }

    fn run(mut self, cmds: Receiver<Cmd>) {
        let mut last_ping = Instant::now();
        // Ping en cours de mesure (envoyé à cet instant).
        let mut ping_sent: Option<Instant> = None;
        // (v314) Dernier message reçu du relais (voir `SILENCE_MAX`).
        let mut heard = Instant::now();
        loop {
            // (v352) Une carte prise en tâche de fond est revenue.
            if let Ok(c) = self.maps_back.1.try_recv() {
                if let Err(e) = self.handle(c) {
                    log::warn!("relais : {e:#}");
                }
                continue;
            }
            // Commandes du jeu (sans attendre si une connexion est ouverte).
            let cmd = if self.chan.is_some() {
                match cmds.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            } else {
                match cmds.recv_timeout(Duration::from_millis(100)) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            };
            if let Some(cmd) = cmd {
                if let Err(e) = self.handle(cmd) {
                    log::warn!("relais : {e:#}");
                    if e.downcast_ref::<Offline>().is_some() {
                        // Le message utile est la cause (« Relais injoignable… »).
                        self.emit(Event::Offline(format!("{:#}", e.root_cause())));
                    } else {
                        self.emit(Event::Error(format!("{e:#}")));
                    }
                }
                // (Une commande peut attendre une réponse, ou calculer longtemps.)
                heard = Instant::now();
                continue;
            }
            // Sans connexion au relais : plus de voie rapide, plus de routes à porter.
            if self.chan.is_none() {
                self.close_fast();
                self.passeur = None;
                heard = Instant::now();
            }
            self.tend_passeur();
            self.tend_tunnels();
            // Messages poussés par le relais, envois déposés par le jeu.
            let Some(chan) = self.chan.as_mut() else {
                continue;
            };
            let got = match chan.recv_any::<Response>(Duration::from_millis(4)) {
                Ok(Some(Incoming::Msg(r))) => {
                    heard = Instant::now();
                    Ok(Some(r))
                }
                Ok(Some(Incoming::Push(b))) => chan.send_raw(&b).map(|_| None),
                // (v314) Relais muet : perdu (voir `SILENCE_MAX`).
                Ok(None)
                    if silent_after(
                        self.patience,
                        heard.elapsed(),
                        last_ping > heard,
                        last_ping.elapsed(),
                    ) =>
                {
                    Err(anyhow!("le relais ne répond plus"))
                }
                Ok(None) => Ok(None),
                // (v344) Un message poussé illisible (relais d'une autre version du jeu) :
                // laissé, la connexion reste. Avant, elle était tenue pour perdue.
                Err(e) if unreadable(&e) => {
                    if !self.unreadable_said {
                        self.unreadable_said = true;
                        log::warn!("relais : {UNREADABLE} ({e:#})");
                    }
                    Ok(None)
                }
                Err(e) => Err(e),
            };
            let mut measured = None;
            let got = got.and_then(|r| {
                // Pong : aller-retour mesuré, dit au relais (et au jeu).
                if matches!(r, Some(Response::Pong)) {
                    if let Some(t) = ping_sent.take() {
                        let ms = t.elapsed().as_millis().min(u16::MAX as u128) as u16;
                        measured = Some(ms);
                        chan.send(&Request::Rtt { ms })?;
                    }
                    return Ok(None);
                }
                // Pong perdu (répondu pendant une requête) : on remesure.
                if ping_sent.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) {
                    ping_sent = None;
                }
                let every = if ping_sent.is_none() {
                    RTT_EVERY
                } else {
                    KEEPALIVE
                };
                if last_ping.elapsed() > every {
                    last_ping = Instant::now();
                    ping_sent = Some(last_ping);
                    chan.send(&Request::Ping)?;
                }
                Ok(r)
            });
            if let Some(ms) = measured {
                self.emit(Event::Rtt(ms));
            }
            match got {
                // (v344) Pas un message poussé : la réponse en retard d'une requête d'avant.
                Ok(Some(r)) if !r.is_push() && self.late_pending() => self.late_reply(r),
                Ok(Some(r)) => self.on_push(r),
                Ok(None) => {}
                Err(_) => {
                    self.chan = None;
                    self.emit(Event::Lost);
                    self.emit(Event::LoggedOut);
                    self.emit(Event::Error("Connexion au relais perdue.".into()));
                }
            }
        }
    }

    /// Message poussé par le relais (parties, données de jeu).
    fn on_push(&mut self, r: Response) {
        // Mesure de l'aller-retour par le relais : réponse immédiate.
        if let Response::Probe { nonce } = r {
            if let Some(c) = self.chan.as_mut() {
                let _ = c.send(&Request::Echo { nonce });
            }
            return;
        }
        if matches!(r, Response::RoomClosed | Response::Kicked { .. }) {
            self.close_fast();
        }
        let r = match r {
            Response::FastGuest {
                route,
                key,
                passeurs,
                turn,
            } => {
                let way = crate::proto::FastWay {
                    peer: 0,
                    route,
                    key,
                    passeurs,
                    turn,
                };
                self.set_fast(crate::fast::TO_HOST, vec![way.way()]);
                return;
            }
            Response::FastHost { ways } => {
                let ways = ways.iter().map(|w| w.way()).collect();
                self.set_fast(crate::fast::TO_GUEST, ways);
                return;
            }
            Response::NearWay {
                peer,
                route,
                key,
                dir,
                send,
                turn,
            } => {
                let way = turn.map(|t| {
                    let w = crate::proto::FastWay {
                        peer,
                        route,
                        key,
                        passeurs: Vec::new(),
                        turn: Some(t),
                    };
                    (w.way(), dir, send)
                });
                self.set_near(peer, way);
                return;
            }
            Response::TunnelWay {
                node,
                route,
                host,
                own,
                passeurs,
                turn,
            } => {
                let vias = passeurs
                    .iter()
                    .map(|h| crate::fast::Via {
                        addr: std::net::SocketAddr::from((h.addr, h.port)),
                        seal: h.seal,
                    })
                    .collect();
                crate::fast::tunnel_given(
                    crate::fast::TunnelRoute {
                        node,
                        route,
                        host,
                        vias,
                        turn: turn.map(|h| h.via()),
                    },
                    own,
                );
                return;
            }
            Response::NetLogWanted { on } => {
                self.relay_logs = on;
                return;
            }
            Response::WorldsForgotten { worlds } => {
                self.emit(Event::WorldsForgotten(worlds));
                return;
            }
            // (v353) Les OP du serveur de construction où l'on est.
            Response::Ops { ops } => {
                self.emit(Event::Ops(ops));
                return;
            }
            Response::RelayLevel { level } => {
                self.relay_level = level;
                // (v352) Les cartes que ce jeu sert, pour que les autres les prennent ici.
                // (Dépôt) Une fois connecté seulement : le niveau est dit aussi dès le bonjour,
                // puis redit à l'entrée du compte.
                if self.logged {
                    self.announce_maps();
                    self.dire_famille();
                }
                self.emit(Event::RelayLevel(level));
                return;
            }
            Response::PasseursKnown { n } => {
                self.relay_passeurs = n > 0;
                if n > 0 {
                    crate::fast::note_passeurs();
                }
                return;
            }
            Response::PasseurLink {
                lot,
                route,
                seal,
                dir,
                addr,
                port,
            } => {
                if let Some(ps) = self.passeur.as_ref().filter(|ps| ps.on) {
                    let from = std::net::SocketAddr::from((addr, port));
                    ps.p.set_link(lot, route, seal, dir, from);
                }
                return;
            }
            Response::PasseurTask { lot, routes } => {
                if let Some(ps) = self.passeur.as_ref().filter(|ps| ps.on) {
                    ps.p.set_lot(lot, &routes);
                    log::info!("passeur : {} route(s) portée(s)", ps.p.routes());
                }
                return;
            }
            r => r,
        };
        let e = match r {
            Response::PeerJoined {
                peer,
                pseudo,
                party,
            } => Event::PeerJoined {
                peer,
                pseudo,
                party,
            },
            Response::PartyInvite { from } => Event::PartyInvite(from),
            Response::Invited { from, room, name } => Event::Invited { from, room, name },
            Response::InviteDeclined { by, name } => Event::InviteDeclined { by, name },
            Response::BuildMatch { host, open, origin } => Event::BuildMatch { host, open, origin },
            Response::MatchPeer {
                peer,
                pseudo,
                joined,
            } => Event::MatchPeer {
                peer,
                pseudo,
                joined,
            },
            Response::FriendAdded { from, mutual } => Event::FriendAdded { from, mutual },
            Response::DirectLink {
                owner,
                wanted,
                node,
            } => Event::DirectLink {
                owner,
                wanted,
                node,
            },
            Response::SkinChanged { pseudo } => Event::SkinChanged(pseudo),
            Response::Party { id, members } => Event::Party { id, members },
            Response::PartyGo { room, map, map_sig } => Event::PartyGo { room, map, map_sig },
            Response::RoomFamily {
                room,
                famille,
                raison,
                jusqu_a,
            } => Event::RoomFamily {
                room,
                famille,
                raison,
                jusqu_a,
            },
            Response::SearchElsewhere {
                relay_key,
                relay_node,
                relay_name,
                room,
                map,
                map_sig,
            } => Event::SearchElsewhere {
                relay_key,
                relay_node,
                relay_name,
                room,
                map,
                map_sig,
            },
            Response::PeerLeft { peer } => Event::PeerLeft(peer),
            Response::RoomClosed => Event::RoomClosed,
            Response::Promoted { members, old_host } => Event::Promoted { members, old_host },
            Response::GarantTask {
                room,
                map_sig,
                map,
                members,
                standby,
            } => Event::GarantTask {
                room,
                map_sig,
                map,
                members,
                standby,
            },
            Response::BackupIs { peer } => Event::BackupIs(peer),
            Response::Judge {
                conflict,
                seq,
                host_pos,
                audit_pos,
            } => Event::Judge {
                conflict,
                seq,
                host_pos,
                audit_pos,
            },
            Response::Voice { from, data } => Event::Voice { from, data },
            Response::HostChanged { host } => Event::HostChanged(host),
            Response::Kicked { reason } => Event::Kicked(reason),
            Response::Slain { by } => Event::Slain(by),
            Response::SetGamemode { mode, by } => Event::SetGamemode { mode, by },
            Response::BulkDone { id, error } => Event::BulkDone { id, error },
            Response::SetTime { hours, fixed } => Event::SetTime { hours, fixed },
            Response::SetWeather { kind, left, fixed } => Event::SetWeather { kind, left, fixed },
            Response::SeedLock {
                locked,
                allowed,
                seed,
            } => Event::SeedLock {
                locked,
                allowed,
                seed,
            },
            Response::Zeus {
                seq,
                act,
                why,
                holder,
                charges,
                sky_hits,
                expires,
                permit,
            } => Event::Zeus {
                seq,
                act,
                why,
                holder,
                charges,
                sky_hits,
                expires,
                permit,
            },
            Response::BuildSpawn { pos, yaw, pitch } => Event::BuildSpawn { pos, yaw, pitch },
            Response::Arbitrate { case, map_sig, map } => Event::Arbitrate { case, map_sig, map },
            Response::Evidence {
                case,
                part,
                of,
                data,
            } => Event::Evidence {
                case,
                part,
                of,
                data,
            },
            Response::FromPeer { peer, data } => Event::FromPeer { peer, data },
            Response::FromHost { data } => Event::FromHost(data),
            Response::Witness { peer, data } => Event::Witness { peer, data },
            Response::Zones { gained, lost } => Event::Zones { gained, lost },
            Response::BuildGarant { room } => Event::BuildGarant(room),
            Response::ShardTask {
                room,
                region,
                peer,
                peer_expires,
                slot,
                root,
                province,
            } => Event::ShardTask {
                room,
                region,
                peer,
                peer_expires,
                slot,
                root,
                province,
            },
            r @ (Response::ProvinceTask { .. }
            | Response::ProvinceCopy { .. }
            | Response::ProvincePromote { .. }
            | Response::ProvinceSeed { .. }
            | Response::ProvinceLeased { .. }
            | Response::ProvinceArchived { .. }
            | Response::ProvinceMark { .. }
            | Response::ProvinceConfirmed { .. }
            | Response::ProvinceStop { .. }
            | Response::ProvinceSettings { .. }
            | Response::ProvinceBagLent { .. }
            | Response::ProvinceBagRecall { .. }
            | Response::ProvinceBulk { .. }
            | Response::ProvinceChildren { .. }
            | Response::ProvinceParent { .. }
            | Response::ProvinceNeighbours { .. }
            | Response::ProvinceSlay { .. }
            | Response::GarantCall { .. }) => Event::Province(r),
            Response::Provinces { list } => Event::Provinces(list),
            Response::ShardPeers { region, list, sov } => Event::ShardPeers { region, list, sov },
            Response::RootEdits {
                region,
                edits,
                certs,
            } => Event::RootEdits {
                region,
                edits,
                certs,
            },
            Response::StandbyTask { room, root, info } => Event::StandbyTask { room, root, info },
            r @ (Response::Replica { .. }
            | Response::ReplicaBag { .. }
            | Response::ReplicaMode { .. }
            | Response::StandbyStored { .. }) => Event::Replica(r),
            Response::Standby { at } => Event::Standby(at),
            Response::Beat {
                t,
                committee,
                standby,
                paused,
            } => Event::Beat {
                t,
                committee,
                standby,
                paused,
            },
            Response::WitnessTask { room, root, cert } => Event::WitnessTask { room, root, cert },
            Response::Committee { committee } => Event::Committee(committee),
            Response::Released { room, sig } => Event::Released { room, sig },
            Response::Paused { paused } => Event::Paused(paused),
            Response::Audit {
                id,
                room,
                region,
                epoch,
                key,
                root,
                floor_t,
                batch,
            } => Event::Audit {
                id,
                room,
                region,
                epoch,
                key,
                root,
                floor_t,
                batch,
            },
            Response::WorldBeat { room, paused } => Event::WorldBeat { room, paused },
            Response::VoiceFrom { from, data } => Event::VoiceFrom { from, data },
            Response::Shards { list } => Event::Shards(list),
            Response::ShardTicket {
                room,
                pseudo,
                expires,
                sig,
                cert,
                root,
            } => Event::ShardTicket {
                room,
                pseudo,
                expires,
                sig,
                cert,
                root,
            },
            Response::FromZone { peer, chunk, data } => Event::FromZone { peer, chunk, data },
            // Banni pendant la session : déconnecté.
            Response::Error { code, message } => {
                if code == ErrorCode::Banned {
                    self.chan = None;
                    self.emit(Event::LoggedOut);
                }
                Event::Error(error_text(code, &message))
            }
            _ => return,
        };
        self.emit(e);
    }

    /// Nouvelle connexion au relais (vérifie sa clé). Relais trouvé automatiquement : en cas
    /// d'échec on en cherche un autre, sans rien montrer au joueur (trois essais).
    fn connect(&mut self) -> Result<()> {
        let tries = if self.resolve.is_some() { 3 } else { 1 };
        let mut last = None;
        for n in 1..=tries {
            match self.connect_once() {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if n < tries {
                        log::info!("connexion au relais : {e:#} — nouvel essai ({n}/{tries})");
                    }
                    last = Some(e);
                }
            }
        }
        Err(last.expect("au moins un essai").context(Offline))
    }

    fn connect_once(&mut self) -> Result<()> {
        if self.addr.is_empty() && self.resolve.is_some() {
            {
                self.emit(Event::Progress("Recherche d'un relais en ligne…"));
                let Some(r) = &mut self.resolve else {
                    unreachable!()
                };
                let (addr, key) = r()?;
                self.addr = addr;
                self.pinned = key;
            }
        }
        self.emit(Event::Progress("Connexion au relais…"));
        let (mut chan, key) = match Channel::connect(&self.addr, TIMEOUT) {
            Ok(c) => c,
            Err(e) => {
                let addr = self.addr.clone();
                // Relais trouvé automatiquement : on en cherchera un autre la prochaine fois.
                if self.resolve.is_some() {
                    self.addr.clear();
                    self.pinned = None;
                }
                return Err(anyhow!("Relais injoignable ({addr}) : {e}"));
            }
        };
        match self.pinned {
            Some(p) if p != key => {
                return Err(anyhow!(
                    "Le relais {} a changé de clé : connexion refusée (faux relais possible). \
                     Si c'est voulu, efface relay_key dans options.txt.",
                    self.addr
                ))
            }
            None => {
                self.pinned = Some(key);
                self.emit(Event::Pinned(key));
            }
            _ => {}
        }
        self.relay_pub = key;
        let name = if self.garant {
            "minelib-garant"
        } else {
            "minelib"
        };
        // (Dépôt) « niveau » : ce jeu sait lire le niveau du relais dès le bonjour, avant de
        // se connecter (`proto::HELLO_WANTS_LEVEL`). Rien n'est annoncé au relais avant.
        self.logged = false;
        chan.send(&Request::Hello {
            protocol: proto::PROTOCOL,
            client: format!(
                "{name} {} v{} {} {}",
                env!("CARGO_PKG_VERSION"),
                GAME_VERSION.load(std::sync::atomic::Ordering::Relaxed),
                proto::HELLO_WANTS_LEVEL,
                proto::HELLO_KNOWS_DOUBLE
            ),
        })?;
        self.emit(Event::Relay {
            addr: self.addr.clone(),
            key,
        });
        match chan.recv::<Response>()? {
            Response::Hello {
                pow_bits, relay, ..
            } => {
                self.pow_bits = pow_bits;
                self.relay_name = relay.chars().take(48).collect();
            }
            Response::Error { code, message } => {
                // (v314) Relais d'une autre version du jeu, trouvé automatiquement : on
                // en cherchera un autre au prochain essai (la recherche écarte ceux qui ne
                // parlent pas le même protocole). Avant, le jeu y revenait sans fin.
                if matches!(code, ErrorCode::Protocol) && self.resolve.is_some() {
                    self.addr.clear();
                    self.pinned = None;
                }
                return Err(anyhow!(error_text(code, &message)));
            }
            r => return Err(anyhow!("réponse inattendue : {r:?}")),
        }
        self.chan = Some(chan);
        self.late.clear();
        Ok(())
    }

    /// Envoie une requête et attend sa réponse ; les messages poussés reçus entre-temps
    /// sont transmis au jeu.
    fn request(&mut self, req: &Request) -> Result<Response> {
        self.chan
            .as_mut()
            .ok_or_else(|| anyhow!("pas connecté"))?
            .send(req)?;
        let end = Instant::now() + TIMEOUT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let chan = self.chan.as_mut().ok_or_else(|| anyhow!("pas connecté"))?;
            let got = chan.recv_any::<Response>(left).map_err(|e| {
                // (v344) Avant : « Found a bool that wasn't 0 or 1 » (26 novembre, 02:38).
                if unreadable(&e) {
                    anyhow!("{UNREADABLE} ({e:#})")
                } else {
                    e
                }
            })?;
            match got {
                None => {
                    self.late.push_back(Instant::now());
                    return Err(anyhow!("le relais ne répond pas"));
                }
                Some(Incoming::Push(b)) => chan.send_raw(&b)?,
                Some(Incoming::Msg(r)) if r.is_push() => self.on_push(r),
                Some(Incoming::Msg(Response::Pong)) if !matches!(req, Request::Ping) => {}
                // (v344) La réponse d'une requête d'avant, arrivée après son délai : pas la
                // nôtre (elle vient après).
                Some(Incoming::Msg(r)) if self.late_pending() => self.late_reply(r),
                Some(Incoming::Msg(r)) => return Ok(r),
            }
        }
    }

    /// (v344) Une réponse en retard est-elle attendue ? (Au-delà de `LATE_KEEP`, on ne
    /// l'attend plus : le relais l'aurait donnée.)
    fn late_pending(&mut self) -> bool {
        while self.late.front().is_some_and(|t| t.elapsed() > LATE_KEEP) {
            self.late.pop_front();
        }
        !self.late.is_empty()
    }

    /// (v344) Réponse arrivée après le délai de sa requête : ce qu'elle dit d'elle-même arrive
    /// quand même au jeu (le skin de qui, le texte d'une commande d'OP, un refus) ; le reste
    /// est laissé.
    fn late_reply(&mut self, r: Response) {
        self.late.pop_front();
        match r {
            Response::Skin { pseudo, png } => self.emit(Event::Skin { pseudo, png }),
            Response::ServerAdmin { text }
                if !text.is_empty() && text != proto::RESPAWN_FOLLOWS =>
            {
                self.emit(Event::ServerAdmin(text))
            }
            Response::Error { code, message } => {
                self.emit(Event::Error(error_text(code, &message)))
            }
            _ => log::debug!("relais : réponse arrivée après son délai, laissée"),
        }
    }

    fn handle(&mut self, cmd: Cmd) -> Result<()> {
        // On change de partie : la voie rapide de la précédente se ferme.
        if matches!(
            cmd,
            Cmd::Host { .. }
                | Cmd::Join(_)
                | Cmd::WakeKept(_)
                | Cmd::WakeStored { .. }
                | Cmd::Search { .. }
                | Cmd::Leave
        ) {
            self.close_fast();
        }
        // (v425) Durée au journal : seulement pour la connexion au compte en cours de
        // traitement (`Cmd::Login` la note), jamais pour une demande d'avant.
        self.login_at = None;
        match cmd {
            Cmd::Register { pseudo, password } => {
                if !proto::valid_pseudo(&pseudo) {
                    return Err(anyhow!(error_text(ErrorCode::BadPseudo, "")));
                }
                if !proto::valid_password(&password) {
                    return Err(anyhow!(error_text(ErrorCode::BadPassword, "")));
                }
                self.chan = None;
                self.connect()?;
                self.emit(Event::Progress("Création des clés du compte…"));
                let keys = crypto::derive(&pseudo, &password)?;
                let id = crypto::new_identity();
                let pubkey = id.verifying_key().to_bytes();
                self.emit(Event::Progress("Preuve de travail…"));
                let pow = crypto::pow_solve(&pseudo, &pubkey, self.pow_bits);
                let vault = crypto::seal_identity(&keys, &id);
                match self.request(&Request::Register {
                    pseudo: pseudo.clone(),
                    pubkey,
                    auth: keys.auth,
                    vault,
                    pow,
                })? {
                    Response::Registered { .. } => {}
                    Response::Error { code, message } => {
                        return Err(anyhow!(error_text(code, &message)))
                    }
                    r => return Err(anyhow!("réponse inattendue : {r:?}")),
                }
                self.login(&pseudo, &keys, None, None)
            }
            Cmd::GarantLogin { cert, key } => {
                self.chan = None;
                self.connect()?;
                let challenge = match self.request(&Request::GarantLogin { cert: cert.clone() })? {
                    Response::TakeoverChallenge { challenge, .. } => challenge,
                    r => return self.unexpected(r),
                };
                use ed25519_dalek::Signer;
                let signature = key.sign(&challenge).to_bytes().to_vec();
                match self.request(&Request::GarantProve { signature })? {
                    Response::Welcome { pseudo, .. } => {
                        self.pseudo = pseudo.clone();
                        self.emit(Event::Identity(key));
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        self.emit(Event::LoggedIn {
                            pseudo,
                            fingerprint: String::new(),
                            totp: false,
                        });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::WitnessLogin { cert, key } => {
                self.chan = None;
                self.connect()?;
                let challenge = match self.request(&Request::WitnessLogin { cert })? {
                    Response::TakeoverChallenge { challenge, .. } => challenge,
                    r => return self.unexpected(r),
                };
                use ed25519_dalek::Signer;
                let signature = key.sign(&challenge).to_bytes().to_vec();
                match self.request(&Request::WitnessProve { signature })? {
                    Response::Done => {
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::Doze { room } => match self.request(&Request::Doze { room })? {
                Response::Dozed { room } => {
                    // Plus rien à se dire : la connexion se ferme (sans `Lost`).
                    self.chan = None;
                    self.emit(Event::Dozed { room });
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Wake { room, cert, key } => {
                self.chan = None;
                self.connect()?;
                let challenge = match self.request(&Request::Wake {
                    room,
                    cert: cert.clone(),
                })? {
                    Response::TakeoverChallenge { challenge, .. } => challenge,
                    r => return self.unexpected(r),
                };
                self.prove_takeover(cert, key, challenge)
            }
            Cmd::Takeover { cert, key, expect } => {
                self.chan = None;
                self.connect()?;
                let (challenge, proof) =
                    match self.request(&Request::Takeover { cert: cert.clone() })? {
                        Response::TakeoverChallenge { challenge, proof } => (challenge, proof),
                        r => return self.unexpected(r),
                    };
                // Un relais de secours qui ne prouve pas que les gardiens lui ont confié le
                // monde (ou que le relais du monde s'est arrêté) : on n'y entre pas.
                if let Some(at) = &expect {
                    if !proof.is_some_and(|p| p.check(&at.root, at.room, &at.pseudo)) {
                        self.chan = None;
                        self.emit(Event::Error(
                            "Le relais de secours ne prouve pas qu'il a repris le monde.".into(),
                        ));
                        return Ok(());
                    }
                }
                self.prove_takeover(cert, key, challenge)
            }
            Cmd::RegionHost {
                room,
                region,
                slot,
                pseudo,
                signer,
                token,
            } => {
                self.chan = None;
                self.connect()?;
                match self.request(&Request::RegionHost {
                    room,
                    region,
                    slot,
                    pseudo,
                    signer,
                    token,
                })? {
                    Response::Welcome { pseudo, .. } => {
                        self.pseudo = pseudo.clone();
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        self.emit(Event::LoggedIn {
                            pseudo,
                            fingerprint: String::new(),
                            totp: false,
                        });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::ProvinceFollow {
                room,
                province,
                epoch,
                pseudo,
                signer,
                token,
                node,
                addr,
                key,
            } => {
                self.chan = None;
                self.connect()?;
                match self.request(&Request::ProvinceFollow {
                    room,
                    province,
                    epoch,
                    pseudo,
                    signer,
                    token,
                    node,
                    addr,
                    key,
                })? {
                    Response::Welcome { pseudo, .. } => {
                        self.pseudo = pseudo;
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::ProvinceChild {
                room,
                province,
                size,
                epoch,
                pseudo,
                signer,
                token,
                standby,
            } => {
                self.chan = None;
                self.connect()?;
                match self.request(&Request::ProvinceChild {
                    room,
                    province,
                    size,
                    epoch,
                    pseudo,
                    signer,
                    token,
                    standby,
                })? {
                    Response::Welcome { pseudo, .. } => {
                        self.pseudo = pseudo;
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::ShardLogin {
                room,
                pseudo,
                expires,
                sig,
                cert,
            } => {
                self.chan = None;
                self.connect()?;
                match self.request(&Request::ShardLogin {
                    room,
                    pseudo,
                    expires,
                    sig,
                    cert,
                })? {
                    Response::Welcome { pseudo, .. } => {
                        self.pseudo = pseudo.clone();
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        self.emit(Event::LoggedIn {
                            pseudo,
                            fingerprint: String::new(),
                            totp: false,
                        });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::Warm => {
                if self.chan.is_some() {
                    return Ok(());
                }
                let t = Instant::now();
                self.warming = true;
                let joined = self.connect_once();
                self.warming = false;
                match joined {
                    Ok(()) => log::info!(
                        "relais « {} » joint d'avance, en {:.2} s : la connexion au compte ne le cherche plus",
                        self.relay_name,
                        t.elapsed().as_secs_f32()
                    ),
                    Err(e) => log::info!(
                        "relais cherché d'avance : {e:#} (la connexion au compte réessaie)"
                    ),
                }
                Ok(())
            }
            Cmd::Login {
                pseudo,
                password,
                totp,
                backup,
                device,
            } => {
                self.login_at = Some(Instant::now());
                // (v425) La connexion ouverte d'avance (`Cmd::Warm`) est refaite, comme
                // toujours : le relais est déjà connu (même adresse, même clé vérifiée), il
                // n'est plus cherché.
                self.chan = None;
                // (v522) Ce que le relais de ce PC garde de la double authentification du compte :
                // son secret part avec lui sur tout relais qui ne l'a pas.
                let local = self.move_home.take();
                let backup_ici = backup.clone();
                // Les clés du compte se calculent (une seconde environ) pendant qu'on
                // cherche le relais et qu'on s'y connecte.
                let (p, w) = (pseudo.clone(), password.clone());
                // (v240) Clés du compte gardées à la place du mot de passe (clé d'accès) :
                // rien à calculer.
                let deriving = std::thread::spawn(move || match crypto::keys_from_password(&w) {
                    Some(k) => Ok(k),
                    None => crypto::derive(&p, &w),
                });
                self.connect()?;
                self.emit(Event::Progress("Vérification du mot de passe…"));
                let keys = deriving
                    .join()
                    .map_err(|_| anyhow!("calcul des clés du compte interrompu"))??;
                // (v345) Déménagement : seulement vers un relais officiel (clé vérifiée par la
                // connexion), et il faut un code de la 2FA qui part avec le compte. Sans code,
                // il est demandé d'abord ; la connexion suivante le donnera.
                let home = local.clone().filter(|h| {
                    h.official.contains(&self.relay_pub) && !self.no_move.contains(&self.relay_pub)
                });
                // (v522) Sur le relais de ce PC, son secret est celui de la double
                // authentification du compte ici (rangé au dépôt à la connexion, s'il n'y est pas).
                self.double_connu = local
                    .as_ref()
                    .filter(|h| h.relay == self.relay_pub)
                    .map(|h| h.totp.clone());
                // (Un mot de passe faux, que le coffre de ce PC refuse : il est dit d'abord.)
                let vault_opens = backup
                    .as_ref()
                    .is_none_or(|v| crypto::open_identity(&keys, v).is_ok());
                if home.is_some() && totp.is_none() && vault_opens {
                    self.move_home = local;
                    self.emit(Event::NeedTotp);
                    return Ok(());
                }
                let wrong = error_text(ErrorCode::WrongCredentials, "");
                let first = self.login_double(&pseudo, &keys, totp, device, backup_ici.as_deref(), local.as_ref());
                match first {
                    // (v344) Sans copie du compte sur ce PC : peut-être un compte qu'un autre
                    // relais garde (celui où il a été créé). Avant, seulement « Pseudo ou mot
                    // de passe incorrect » (26 novembre, l'autre PC de Viendax).
                    Err(e) if e.to_string() == wrong && backup.is_none() => Err(anyhow!(
                        "{wrong} Ou ce relais (« {} ») ne connaît pas ton compte : il est gardé \
                         par le relais où tu l'as créé. Connecte-toi une fois ici depuis un PC \
                         où le compte est déjà ouvert : il y sera copié. Ou retrouve-le avec ta \
                         clé de secours.",
                        self.relay_name
                    )),
                    Err(e) if e.to_string() == wrong && backup.is_some() => {
                        // Compte inconnu de ce relais (nouveau relais) : réinscription avec
                        // le coffre gardé, s'il s'ouvre avec ce mot de passe.
                        let vault = backup.unwrap_or_default();
                        let id = crypto::open_identity(&keys, &vault).map_err(|_| e)?;
                        let pubkey = id.verifying_key().to_bytes();
                        // (v345) Vers un relais officiel : le compte entier, 2FA comprise. (v522)
                        // Vers tout relais : sa double authentification part avec lui quand le
                        // relais de ce PC l'a (« je dois pas pouvoir finir sur une map sans jamais
                        // avoir rentré le 2fa du compte s'il en a un ») ; il faut un code, demandé
                        // d'abord. Sinon, recopié sans elle : le relais la demande s'il sait,
                        // par l'avis du compte au dépôt, que le compte en a une.
                        let carry = home
                            .clone()
                            .or_else(|| local.clone().filter(|_| !self.no_move.contains(&self.relay_pub)));
                        if carry.is_some() && totp.is_none() {
                            self.move_home = local;
                            self.emit(Event::NeedTotp);
                            return Ok(());
                        }
                        let pow = crypto::pow_solve(&pseudo, &pubkey, self.pow_bits);
                        if let (Some(h), Some(code)) = (&carry, totp) {
                            self.emit(Event::Progress(if home.is_some() {
                                "Déménagement du compte sur le relais officiel…"
                            } else {
                                "Compte transféré sur ce relais, avec sa double authentification…"
                            }));
                            match self.request(&Request::AccountMove {
                                pseudo: pseudo.clone(),
                                pubkey,
                                auth: keys.auth,
                                vault: vault.clone(),
                                pow,
                                totp: h.totp.clone(),
                                code,
                                devices: h.devices.clone(),
                            }) {
                                Ok(Response::Moved { device: token, .. }) => {
                                    log::info!(
                                        "compte déménagé sur le relais « {} », avec sa double \
                                         authentification",
                                        self.relay_name
                                    );
                                    self.emit(Event::DeviceTrusted {
                                        pseudo: pseudo.clone(),
                                        token,
                                    });
                                    if home.is_some() {
                                        self.emit(Event::AccountMoved {
                                            pseudo: pseudo.clone(),
                                            relay: self.relay_name.clone(),
                                            key: self.relay_pub,
                                        });
                                    }
                                    self.double_connu = Some(h.totp.clone());
                                    return self.login(&pseudo, &keys, None, Some(token));
                                }
                                Ok(r) => return self.unexpected(r),
                                // Relais officiel d'une version d'avant : il ne connaît pas la
                                // demande et ferme la connexion. Le compte y est recopié comme
                                // avant, sans sa double authentification.
                                Err(err) => {
                                    log::warn!(
                                        "déménagement du compte : {err:#} — recopié sans sa \
                                         double authentification"
                                    );
                                    self.no_move.push(self.relay_pub);
                                    self.connect()?;
                                }
                            }
                        }
                        self.emit(Event::Progress("Compte transféré sur ce relais…"));
                        match self.request(&Request::Register {
                            pseudo: pseudo.clone(),
                            pubkey,
                            auth: keys.auth,
                            vault,
                            pow,
                        })? {
                            Response::Registered { .. } => {}
                            r => return self.unexpected(r),
                        }
                        log::info!(
                            "compte copié sur le relais « {} » (il ne l'avait pas)",
                            self.relay_name
                        );
                        self.emit(Event::AccountCopied {
                            pseudo: pseudo.clone(),
                            relay: self.relay_name.clone(),
                        });
                        self.login_double(&pseudo, &keys, totp, device, backup_ici.as_deref(), local.as_ref())
                    }
                    // (v345) Le relais officiel avait déjà le compte : recopié sans sa 2FA
                    // (avec son coffre, par un autre PC), elle lui est rendue ; avec, rien à
                    // faire.
                    Ok(()) => match (&home, totp, self.welcome_totp) {
                        (Some(h), Some(code), Some(false)) => {
                            match self.request(&Request::AccountTotp {
                                totp: h.totp.clone(),
                                code,
                                devices: h.devices.clone(),
                            }) {
                                Ok(Response::TotpOn) => {
                                    log::info!(
                                        "double authentification rendue au compte sur le relais « {} »",
                                        self.relay_name
                                    );
                                    self.emit(Event::TotpOn);
                                    self.emit(Event::AccountMoved {
                                        pseudo: pseudo.clone(),
                                        relay: self.relay_name.clone(),
                                        key: self.relay_pub,
                                    });
                                    Ok(())
                                }
                                Ok(Response::Error { code, message }) => {
                                    self.emit(Event::Error(format!(
                                        "La double authentification n'a pas été reprise sur ce \
                                         relais : {}",
                                        error_text(code, &message)
                                    )));
                                    Ok(())
                                }
                                Ok(r) => {
                                    log::warn!("double authentification rendue : réponse {r:?}");
                                    Ok(())
                                }
                                Err(err) => {
                                    self.no_move.push(self.relay_pub);
                                    Err(err)
                                }
                            }
                        }
                        (Some(_), Some(_), Some(true)) => {
                            self.emit(Event::AccountMoved {
                                pseudo: pseudo.clone(),
                                relay: self.relay_name.clone(),
                                key: self.relay_pub,
                            });
                            Ok(())
                        }
                        _ => Ok(()),
                    },
                    r => r,
                }
            }
            Cmd::TotpBegin => match self.request(&Request::TotpBegin)? {
                Response::TotpSecret { secret } => {
                    // (v522) Rangé au dépôt avec son avis une fois la double authentification
                    // confirmée.
                    self.totp_nouveau = Some(secret.clone());
                    self.emit(Event::TotpSecret {
                        uri: crate::totp::uri(&self.pseudo, &secret),
                        secret,
                    });
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::TotpConfirm(code) => match self.request(&Request::TotpConfirm { code })? {
                Response::TotpOn => {
                    self.emit(Event::TotpOn);
                    // (v522) Son avis au dépôt (tous les relais où le compte a une copie la
                    // demanderont), et son secret pour ses autres appareils.
                    if let (Some(s), Some(id)) = (self.totp_nouveau.take(), self.identity.clone()) {
                        self.double_connu = Some(s.clone());
                        self.double_pose(&id, true, Some(&s));
                    }
                    // (Secours) La clé de secours vient avec la double authentification.
                    if self.relay_level >= proto::DEPOT_LEVEL {
                        if let Err(e) = self.recovery_new(None) {
                            self.emit(Event::Error(format!("Clé de secours pas créée : {e:#}")));
                        }
                    }
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::TotpDisable(code) => match self.request(&Request::TotpDisable { code })? {
                Response::TotpOff => {
                    self.emit(Event::TotpOff);
                    // (v522) Retirée : son avis au dépôt le dit, et son secret en est effacé.
                    self.double_connu = None;
                    if let Some(id) = self.identity.clone() {
                        self.double_pose(&id, false, None);
                    }
                    // (Secours) Et elle part avec elle : sa sauvegarde est effacée.
                    if self.relay_level >= proto::DEPOT_LEVEL {
                        if let Ok(Response::Recovery { before: Some(b) }) = self.request(&Request::RecoveryClear) {
                            self.depot_oublie(crate::depot::SECOURS, b);
                        }
                    }
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::RecoveryNew { code } => self.recovery_new(code),
            Cmd::Recover { key, password } => self.recover(&key.0, &password.0),
            Cmd::OwnerAdopt { key } => {
                let Some(id) = self.identity.clone().filter(|_| self.logged) else {
                    return Ok(());
                };
                if self.relay_level < proto::DEPOT_LEVEL || !proto::is_owner_key(&key.verifying_key().to_bytes()) {
                    return Ok(());
                }
                let (me, owner) = (id.verifying_key().to_bytes(), key.verifying_key().to_bytes());
                // Ce que ce compte avait signé, et ce que la clé a déjà.
                let droits = self.depot_droits(&me);
                let deja = self.depot_droits(&owner);
                let rights: Vec<String> = droits
                    .into_iter()
                    .filter(|(k, _)| !deja.iter().any(|(d, _)| d == k))
                    .map(|(_, pseudo)| pseudo)
                    .collect();
                let certifs = self.depot_certifs(&me).unwrap_or_default();
                let deja = self.depot_certifs(&owner).unwrap_or_default();
                let maps: Vec<[u8; 32]> = certifs
                    .into_iter()
                    .map(|(sig, _)| sig)
                    .filter(|sig| !deja.iter().any(|(d, _)| d == sig))
                    .collect();
                let (addr, relay, out) = (self.addr.clone(), self.relay_pub, self.out.clone());
                std::thread::Builder::new()
                    .name("propriétaire".into())
                    .spawn(move || {
                        let mut failed = 0;
                        let acts = rights
                            .iter()
                            .map(|pseudo| OwnerCmd::Delegate { pseudo: pseudo.clone(), on: true })
                            .chain(maps.iter().map(|sig| OwnerCmd::Certify { sig: *sig, on: true }));
                        for act in acts {
                            if let Err(e) = owner_act(&addr, relay, &key, act) {
                                failed += 1;
                                log::warn!("propriétaire : reprise d'un acte du compte impossible ({e:#})");
                            }
                        }
                        let _ = out.send(Event::OwnerAdopted {
                            rights: rights.len(),
                            maps: maps.len(),
                            failed,
                        });
                    })?;
                Ok(())
            }
            Cmd::Owner { key, act } => {
                if self.relay_level < proto::DEPOT_LEVEL {
                    return Err(anyhow!(
                        "Ce relais (« {} ») ne connaît pas encore la clé du propriétaire.",
                        self.relay_name
                    ));
                }
                let (addr, relay, out) = (self.addr.clone(), self.relay_pub, self.out.clone());
                std::thread::Builder::new()
                    .name("propriétaire".into())
                    .spawn(move || {
                        let e = owner_act(&addr, relay, &key, act).unwrap_or_else(|e| Event::Error(format!("{e:#}")));
                        let _ = out.send(e);
                    })?;
                Ok(())
            }
            Cmd::Servers(kind) => match self.request(&Request::Servers { kind })? {
                Response::Servers { list } => {
                    self.emit(Event::Servers(list));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            // (v434) La preuve est signée ici, par la clé du compte : elle ne quitte jamais ce
            // jeu. Sans clé (pas encore connecté), rien.
            Cmd::GuestServers(kind) => {
                let Some(id) = self.identity.clone().filter(|_| !self.pseudo.is_empty()) else {
                    return Ok(());
                };
                let at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let sig = id.sign(&proto::invite_proof(&self.pseudo, at)).to_bytes().to_vec();
                match self.request(&Request::GuestServers { kind, at, sig })? {
                    Response::GuestServers { list } => {
                        self.emit(Event::GuestServers { kind, list });
                        Ok(())
                    }
                    // (Un relais qui ne sait pas : rien à montrer de plus.)
                    Response::Error { .. } => Ok(()),
                    r => self.unexpected(r),
                }
            }
            // (v442) Un relais d'avant ne connaît pas ces demandes (il fermerait la connexion) :
            // elles ne partent qu'à un relais de ce niveau.
            Cmd::WorldStates => {
                if self.relay_level < proto::WORLD_LISTS_LEVEL || !self.logged {
                    return Ok(());
                }
                match self.request(&Request::WorldStates)? {
                    Response::WorldStates { list } => {
                        self.emit(Event::WorldStates(list));
                        Ok(())
                    }
                    Response::Error { .. } => Ok(()),
                    r => self.unexpected(r),
                }
            }
            Cmd::StoredServers => {
                if self.relay_level < proto::WORLD_LISTS_LEVEL || !self.logged {
                    return Ok(());
                }
                match self.request(&Request::StoredServers)? {
                    Response::StoredServers { list } => {
                        self.emit(Event::StoredServers(list));
                        Ok(())
                    }
                    Response::Error { .. } => Ok(()),
                    r => self.unexpected(r),
                }
            }
            Cmd::Host {
                kind,
                name,
                map,
                map_sig,
                max_players,
                seed,
                terrain,
            } => match self.request(&Request::Host {
                kind,
                name,
                map,
                map_sig,
                max_players,
                wake: String::new(),
                replace: String::new(),
                code: None,
                seed,
                terrain,
            })? {
                Response::Hosted {
                    room,
                    world,
                    terrain,
                } => {
                    self.emit_world(world);
                    self.emit(Event::WorldTerrain(terrain));
                    self.emit(Event::Hosted(room));
                    Ok(())
                }
                Response::WorldLimit { world, name, totp } => {
                    self.emit(Event::WorldLimit { world, name, totp });
                    Ok(())
                }
                Response::Error { code, message } if kind == 1 => {
                    self.emit(Event::HostRefused(error_text(code, &message)));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::HostReplacing {
                name,
                map,
                map_sig,
                replace,
                code,
                seed,
                terrain,
            } => match self.request(&Request::Host {
                kind: 1,
                name,
                map,
                map_sig,
                max_players: 0,
                wake: String::new(),
                replace,
                code,
                seed,
                terrain,
            })? {
                Response::Hosted {
                    room,
                    world,
                    terrain,
                } => {
                    self.emit_world(world);
                    self.emit(Event::WorldTerrain(terrain));
                    self.emit(Event::Hosted(room));
                    Ok(())
                }
                Response::WorldLimit { world, name, totp } => {
                    self.emit(Event::WorldLimit { world, name, totp });
                    Ok(())
                }
                Response::Error { code, message } => {
                    self.emit(Event::HostRefused(error_text(code, &message)));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::WakeWorld {
                name,
                map,
                map_sig,
                world,
                seed,
                terrain,
            } => match self.request(&Request::Host {
                kind: 1,
                name,
                map,
                map_sig,
                max_players: 0,
                wake: world,
                replace: String::new(),
                code: None,
                seed,
                terrain,
            })? {
                Response::Hosted {
                    room,
                    world,
                    terrain,
                } => {
                    self.emit_world(world);
                    self.emit(Event::WorldTerrain(terrain));
                    self.emit(Event::Hosted(room));
                    Ok(())
                }
                Response::Error { code, message } => {
                    self.emit(Event::HostRefused(error_text(code, &message)));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::RoomStarted(started) => match self.request(&Request::RoomStarted { started })? {
                Response::Done => Ok(()),
                r => self.unexpected(r),
            },
            Cmd::RoomPaused(paused) => match self.request(&Request::RoomPaused { paused })? {
                Response::Done => Ok(()),
                r => self.unexpected(r),
            },
            // (v350) Comme rejoindre : le relais rouvre le monde avec sa copie, on en est
            // l'hôte, et le jeu télécharge la carte.
            Cmd::WakeKept(world) => match self.request(&Request::WakeKept { world })? {
                Response::Joined {
                    room,
                    host,
                    map,
                    map_sig,
                    world,
                    terrain,
                } => {
                    self.emit_world(world);
                    self.emit(Event::WorldTerrain(terrain));
                    self.emit(Event::Joined {
                        room,
                        host,
                        map,
                        map_sig,
                    });
                    Ok(())
                }
                r => self.unexpected(r),
            },
            // (v432) Comme `WakeKept`, ou « pas encore prêt » : le jeu redemande.
            Cmd::WakeStored { home, world } => {
                match self.request(&Request::WakeStored { home, world })? {
                    Response::Joined {
                        room,
                        host,
                        map,
                        map_sig,
                        world,
                        terrain,
                    } => {
                        self.emit_world(world);
                        self.emit(Event::WorldTerrain(terrain));
                        self.emit(Event::Joined {
                            room,
                            host,
                            map,
                            map_sig,
                        });
                        Ok(())
                    }
                    Response::Fetching { done, total } => {
                        self.emit(Event::Fetching { done, total });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::Join(room) => match self.request(&Request::Join { room })? {
                Response::Joined {
                    room,
                    host,
                    map,
                    map_sig,
                    world,
                    terrain,
                } => {
                    self.emit_world(world);
                    self.emit(Event::WorldTerrain(terrain));
                    self.emit(Event::Joined {
                        room,
                        host,
                        map,
                        map_sig,
                    });
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Famille(f) => {
                self.famille = f;
                self.dire_famille();
                Ok(())
            }
            Cmd::Search {
                map_sig,
                map,
                players,
            } => {
                // (v505) La famille d'abord : le relais met ensemble ceux de la même famille.
                self.dire_famille();
                match self.request(&Request::Search {
                    map_sig,
                    map,
                    players,
                })? {
                    Response::Joined {
                        room,
                        host,
                        map,
                        map_sig,
                        world,
                        terrain,
                    } => {
                        self.emit_world(world);
                        self.emit(Event::WorldTerrain(terrain));
                        self.emit(Event::Joined {
                            room,
                            host,
                            map,
                            map_sig,
                        });
                        Ok(())
                    }
                    Response::Hosted {
                        room,
                        world,
                        terrain,
                    } => {
                        self.emit_world(world);
                        self.emit(Event::WorldTerrain(terrain));
                        self.emit(Event::Hosted(room));
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::MapReport => self.oneway(&Request::MapReport),
            // (v311) Accepté : le relais nous sort du monde (`Kicked` suit). Code demandé
            // ou faux : le jeu le (re)demande.
            Cmd::DeleteWorld(code) => match self.request(&Request::DeleteWorld { code })? {
                Response::Done => Ok(()),
                Response::Error {
                    code: ErrorCode::WrongTotp,
                    ..
                } => {
                    self.emit(Event::DeleteWorldCode);
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Report(pseudo) => match self.request(&Request::Report {
                pseudo: pseudo.clone(),
            })? {
                Response::Done => {
                    self.emit(Event::Reported(pseudo));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Ban { pseudo, reason } => match self.request(&Request::Ban {
                pseudo: pseudo.clone(),
                reason,
            })? {
                Response::Done => {
                    self.emit(Event::BanDone(pseudo));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            // (v344) Réapparition : la réponse ne s'affiche pas. Un relais d'avant ne connaît
            // pas l'action (il refuse, ou répond la liste des OP) : pas de placement.
            Cmd::ServerAdmin {
                action: proto::SERVER_RESPAWN,
                pseudo,
                reason,
            } => {
                let r = self.request(&Request::ServerAdmin {
                    action: proto::SERVER_RESPAWN,
                    pseudo,
                    reason,
                })?;
                let placed =
                    matches!(&r, Response::ServerAdmin { text } if text == proto::RESPAWN_FOLLOWS);
                self.emit(Event::RespawnReply { placed });
                Ok(())
            }
            Cmd::ServerAdmin {
                action: proto::SERVER_PASSEUR_INVITE,
                pseudo,
                reason,
            } => match self.request(&Request::ServerAdmin {
                action: proto::SERVER_PASSEUR_INVITE,
                pseudo,
                reason,
            })? {
                Response::ServerAdmin { text } => {
                    self.emit(Event::PasseurInvitation(text));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::ServerAdmin {
                action,
                pseudo,
                reason,
            } => match self.request(&Request::ServerAdmin {
                action,
                pseudo,
                reason,
            })? {
                Response::ServerAdmin { text } => {
                    self.emit(Event::ServerAdmin(text));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::GarantAvailable(on) => {
                self.oneway(&Request::GarantAvailable { on })?;
                // Qui peut être garant peut être passeur (`crate::fast`), (v308) s'il l'a
                // accepté.
                self.set_passeur(on && crate::fast::passeur_allowed())
            }
            Cmd::FastWant(groups) => {
                self.oneway(&Request::FastWant { groups })?;
                Ok(())
            }
            Cmd::Passeur(on) => self.set_passeur(on),
            Cmd::Patience(d) => {
                self.patience = d;
                Ok(())
            }
            Cmd::MoveHome(h) => {
                self.move_home = h;
                Ok(())
            }
            Cmd::PasseurAt { ip, port } => {
                self.passeur_at = Some((ip, port));
                Ok(())
            }
            Cmd::GarantReady => {
                self.oneway(&Request::GarantReady)?;
                Ok(())
            }
            Cmd::CheatFound {
                pseudo,
                kind,
                detail,
            } => {
                // (v505) Ce que voit le garant des familles n'est pas une preuve de script : un
                // relais d'avant le prendrait pour une (`proto::cheat_famille`).
                if proto::cheat_famille(kind) && self.relay_level < proto::FAMILLE_LEVEL {
                    return Ok(());
                }
                self.oneway(&Request::CheatFound {
                    pseudo,
                    kind,
                    detail,
                })?;
                Ok(())
            }
            Cmd::Conflict {
                player,
                seq,
                host_pos,
                audit_pos,
                proof,
            } => {
                self.oneway(&Request::Conflict {
                    player,
                    seq,
                    host_pos,
                    audit_pos,
                    proof,
                })?;
                Ok(())
            }
            Cmd::Verdict { case, guilty } => {
                self.oneway(&Request::Verdict { case, guilty })?;
                Ok(())
            }
            Cmd::Vote {
                conflict,
                auditor_right,
            } => {
                self.oneway(&Request::Vote {
                    conflict,
                    auditor_right,
                })?;
                Ok(())
            }
            Cmd::Unreport(pseudo) => match self.request(&Request::Unreport {
                pseudo: pseudo.clone(),
            })? {
                Response::Done => {
                    self.emit(Event::Unreported(pseudo));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::MatchResult(data) => match self.request(&Request::MatchResult { data })? {
                Response::Done => Ok(()),
                r => self.unexpected(r),
            },
            Cmd::Leaderboard { friends } => {
                match self.request(&Request::Leaderboard { friends })? {
                    Response::Leaderboard { list, me } => {
                        self.emit(Event::Leaderboard { friends, list, me });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::LeaderboardMore { from } => {
                match self.request(&Request::LeaderboardFrom { from })? {
                    Response::Leaderboard { list, .. } => {
                        self.emit(Event::LeaderboardMore { from, list });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::Friend { pseudo, add } => {
                let r = self.request(&Request::Friend { pseudo, add })?;
                self.friends_answer(r)
            }
            Cmd::FriendDecline(pseudo) => {
                let r = self.request(&Request::FriendDecline { pseudo })?;
                self.friends_answer(r)
            }
            Cmd::InviteReply { from, reply } => {
                let r = self.request(&Request::InviteReply { from, reply })?;
                self.friends_answer(r)
            }
            Cmd::PasskeyChallenge => {
                self.chan = None;
                self.connect()?;
                match self.request(&Request::PasskeyChallenge)? {
                    Response::PasskeyChallenge { challenge } => {
                        self.emit(Event::PasskeyChallenge(challenge));
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::PasskeyLogin {
                pseudo,
                id,
                authenticator_data,
                signature,
            } => {
                self.emit(Event::Progress("Vérification de la clé d'accès…"));
                let hw = crate::hw::fingerprints_for(&self.relay_pub);
                let r = self.request(&Request::PasskeyLogin {
                    pseudo: pseudo.clone(),
                    id,
                    authenticator_data,
                    signature,
                    hw,
                })?;
                match r {
                    Response::PasskeyOk { vault, device } => {
                        self.emit(Event::PasskeyOk {
                            pseudo,
                            vault,
                            device,
                        });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::PasskeyAdd {
                id,
                authenticator_data,
                vault,
                name,
            } => {
                let r = self.request(&Request::PasskeyAdd {
                    id,
                    authenticator_data,
                    vault,
                    name,
                })?;
                self.passkeys_answer(r)
            }
            Cmd::PasskeyList => {
                let r = self.request(&Request::PasskeyList)?;
                self.passkeys_answer(r)
            }
            Cmd::PasskeyRemove(id) => {
                let r = self.request(&Request::PasskeyRemove { id })?;
                self.passkeys_answer(r)
            }
            Cmd::Invite(pseudo) => match self.request(&Request::Invite {
                pseudo: pseudo.clone(),
            })? {
                Response::Done => {
                    self.emit(Event::InviteSent(pseudo));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Presence(hidden) => match self.request(&Request::Presence { hidden })? {
                Response::Done => Ok(()),
                r => self.unexpected(r),
            },
            Cmd::Zeus {
                seq,
                act,
                chunk,
                seed,
                charges,
            } => match self.request(&Request::Zeus {
                seq,
                act,
                chunk,
                seed,
                charges,
            })? {
                Response::Done => Ok(()),
                r => self.unexpected(r),
            },
            Cmd::SkinPut(png) => match self.request(&Request::SkinPut { png: png.clone() })? {
                Response::Done => {
                    // (Dépôt) Le dernier skin du compte, gardé aussi hors de ce relais.
                    if let Err(e) = self.depot_skin(&png) {
                        log::warn!("dépôt : skin pas rangé ({e:#})");
                    }
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::SkinGet(pseudo) => match self.request(&Request::SkinGet { pseudo })? {
                Response::Skin { pseudo, png } => {
                    self.emit(Event::Skin { pseudo, png });
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Party { action, pseudo } => {
                match self.request(&Request::Party { action, pseudo })? {
                    Response::Done => Ok(()),
                    r => self.unexpected(r),
                }
            }
            Cmd::Maps => match self.request(&Request::Maps)? {
                Response::Maps { list } => {
                    self.emit(Event::Maps(list));
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::CertifPlayer { pseudo, on } => {
                let Some(id) = self.identity.clone().filter(|_| self.logged) else {
                    return Err(anyhow!("Connecte-toi d'abord."));
                };
                if self.relay_level < proto::DEPOT_LEVEL {
                    return Err(anyhow!(
                        "Ce relais ne tient pas de dépôt : le droit ne peut pas y être enregistré."
                    ));
                }
                let pubkey = match self.request(&Request::Whois { pseudo: pseudo.clone() })? {
                    Response::Whois { pubkey: Some(k) } => k,
                    Response::Whois { pubkey: None } => {
                        return Err(anyhow!("Joueur « {pseudo} » inconnu de ce relais."));
                    }
                    r => return self.unexpected(r),
                };
                let me = id.verifying_key().to_bytes();
                let mut liste = self.depot_droits(&me);
                liste.retain(|(k, _)| *k != pubkey);
                if on {
                    if liste.len() >= 64 {
                        return Err(anyhow!("Déjà 64 joueurs ont ce droit : retires-en un d'abord."));
                    }
                    liste.push((pubkey, pseudo.clone()));
                }
                let total = liste.len();
                self.depot_range(
                    crate::depot::DROITS,
                    crate::depot::adresse(crate::depot::DROITS, &me),
                    crate::depot::cle(crate::depot::DROITS, &me),
                    &id.to_bytes(),
                    postcard::to_allocvec(&liste)?,
                )?;
                self.emit(Event::CertifPlayer { pseudo, on, total });
                Ok(())
            }
            Cmd::CertifRight => {
                let mut ok = false;
                if let Some(id) = self.identity.clone().filter(|_| self.logged) {
                    if self.relay_level >= proto::DEPOT_LEVEL {
                        let me = id.verifying_key().to_bytes();
                        // (Propriétaire) La liste signée par une de ses clés.
                        for owner in proto::owner_keys() {
                            ok = ok || self.depot_droits(&owner).iter().any(|(k, _)| *k == me);
                        }
                        // (Avant ses clés) Celle du compte `CERTIFIER`.
                        if !ok && proto::owner_by_pseudo() {
                            if let Ok(Response::Whois { pubkey: Some(owner) }) = self.request(&Request::Whois {
                                pseudo: proto::CERTIFIER.to_string(),
                            }) {
                                ok = owner != me && self.depot_droits(&owner).iter().any(|(k, _)| *k == me);
                            }
                        }
                    }
                }
                self.emit(Event::CertifRight(ok));
                Ok(())
            }
            Cmd::Visit {
                pseudo,
                key,
                room,
                map_sig,
                avoid,
            } => {
                use ed25519_dalek::Signer;
                self.chan = None;
                // (v505) Le niveau de ce relais-ci, pas celui du relais d'avant (il le dit à la
                // connexion) : sans lui, rien de nouveau ne lui est envoyé.
                self.relay_level = 0;
                self.connect()?;
                // (v505) Sa famille, avant d'entrer : une partie d'une autre famille ne le prend
                // pas.
                self.dire_famille();
                let relay = self.relay_pub;
                let pubkey = key.verifying_key().to_bytes();
                let pow = crypto::pow_solve(&pseudo, &pubkey, self.pow_bits);
                let challenge = match self.request(&Request::VisitorLogin {
                    pseudo: pseudo.clone(),
                    key: pubkey,
                    hw: crate::hw::fingerprints_for(&relay),
                    pow,
                    room,
                    map_sig,
                })? {
                    Response::TakeoverChallenge { challenge, .. } => challenge,
                    r => return self.unexpected(r),
                };
                // La signature ne vaut que pour ce relais (sa clé, vérifiée par le canal
                // chiffré), ce pseudo, cette partie et ce défi.
                let signature = key
                    .sign(&proto::visitor_proof(&relay, &pseudo, room, &challenge))
                    .to_bytes()
                    .to_vec();
                // Les joueurs signalés : jamais en clair, une empreinte courte chacun, qui
                // ne vaut que pour cette entrée.
                let mut marks: Vec<u32> = avoid
                    .iter()
                    .rev()
                    .take(proto::AVOIDS_MAX)
                    .map(|p| proto::avoid_mark(&challenge, p))
                    .collect();
                marks.sort_unstable();
                marks.dedup();
                match self.request(&Request::VisitorProve {
                    signature,
                    avoid: marks,
                })? {
                    Response::Joined {
                        room,
                        host,
                        map,
                        map_sig,
                        world,
                        terrain,
                    } => {
                        // (Pas `logged` : aucun compte n'est connecté ici, rien de ce qu'un
                        // compte annonce à son relais ne part vers celui-ci.)
                        self.pseudo = pseudo.clone();
                        self.emit(Event::Identity(key));
                        if let Some(c) = &self.chan {
                            self.emit(Event::Link(c.pusher()));
                        }
                        self.emit(Event::LoggedIn {
                            pseudo,
                            fingerprint: String::new(),
                            totp: false,
                        });
                        self.emit_world(world);
                        self.emit(Event::WorldTerrain(terrain));
                        self.emit(Event::Joined {
                            room,
                            host,
                            map,
                            map_sig,
                        });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::Avoids(list) => {
                if self.relay_level < proto::COMMON_QUEUE_LEVEL || !self.logged {
                    return Ok(());
                }
                match self.request(&Request::Avoids {
                    list: list.into_iter().take(proto::AVOIDS_MAX).collect(),
                })? {
                    Response::Avoids { list } => {
                        self.emit(Event::Avoids(list));
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::VisitFailed(relay) => {
                if self.relay_level < proto::COMMON_QUEUE_LEVEL || !self.logged {
                    return Ok(());
                }
                match self.request(&Request::VisitFailed { relay })? {
                    Response::Done => Ok(()),
                    r => self.unexpected(r),
                }
            }
            Cmd::DirectLink { owner, node } => {
                if self.relay_level < proto::DIRECT_FRIENDS_LEVEL || !self.logged {
                    return Ok(());
                }
                match self.request(&Request::DirectLink { owner, node })? {
                    Response::DirectLink {
                        owner,
                        wanted,
                        node,
                    } => {
                        self.emit(Event::DirectLink {
                            owner,
                            wanted,
                            node,
                        });
                        Ok(())
                    }
                    r => self.unexpected(r),
                }
            }
            Cmd::CertifSync => {
                match self.certifs_sync(None, true) {
                    Ok(Some(n)) => self.emit(Event::CertifsPosted(n)),
                    Ok(None) => {}
                    Err(e) => log::warn!("cartes certifiées : liste signée pas rangée au dépôt ({e:#})"),
                }
                Ok(())
            }
            Cmd::MapCertify { sig, on } => match self.request(&Request::MapCertify { sig, on })? {
                Response::Done => {
                    self.emit(Event::MapCertified { sig, on });
                    // (v442) Et dans la liste signée de ce compte, au dépôt : les autres relais
                    // la lisent (la certification n'est plus gardée par ce seul relais).
                    match self.certifs_sync(Some((sig, on)), false) {
                        Ok(Some(n)) => self.emit(Event::CertifsPosted(n)),
                        Ok(None) => {}
                        Err(e) => log::warn!("cartes certifiées : liste signée pas rangée au dépôt ({e:#})"),
                    }
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::UploadMap {
                sig,
                name,
                bytes,
                fps,
            } => {
                // À un relais qui sait la lire : en écriture compacte (13 à 20 fois moins
                // d'octets pour une carte importée ; la signature reste celle de la carte).
                let bytes = if self.relay_level >= proto::MAP_PACKED_LEVEL
                    && !crate::compact::is_packed(&bytes)
                {
                    crate::compact::pack_map(&bytes)
                } else {
                    bytes
                };
                let total = bytes.len() as u64;
                let mut offset = 0u64;
                loop {
                    let end = (offset as usize + crate::proto::MAP_PART).min(bytes.len());
                    let data = bytes[offset as usize..end].to_vec();
                    match self.request(&Request::MapPut {
                        sig,
                        name: name.clone(),
                        offset,
                        total,
                        data,
                        fps,
                    })? {
                        Response::MapStored { complete: true, .. } => {
                            self.emit(Event::MapUploaded(sig));
                            // (v352) Ce jeu la sert aussi.
                            if let Some(p) = crate::cartes::get() {
                                p.keep(sig, &bytes);
                                self.announce_maps();
                            }
                            return Ok(());
                        }
                        Response::MapStored { offset: o, .. } => {
                            if o <= offset && end == bytes.len() {
                                return Err(anyhow!("envoi de la carte refusé"));
                            }
                            offset = o;
                            self.emit(Event::MapProgress(
                                sig,
                                o as f32 / total.max(1) as f32,
                                true,
                            ));
                        }
                        Response::Error { code, message } => {
                            self.emit(Event::MapFailed(sig, error_text(code, &message)));
                            return Ok(());
                        }
                        r => return self.unexpected(r),
                    }
                }
            }
            Cmd::DownloadMap(sig) => {
                if self.map_jobs.contains(&sig) {
                    return Ok(());
                }
                // (v352) Aux machines qui l'ont d'abord ; le relais seul en dernier recours.
                if let Some(source) = self.map_sources(sig)? {
                    self.fetch_in_background(vec![source], true);
                    return Ok(());
                }
                self.download_from_relay(sig)
            }
            Cmd::MapFetched { sig, show, got } => {
                self.map_jobs.remove(&sig);
                match got {
                    Ok(bytes) => {
                        self.announce_maps();
                        if show {
                            self.emit(Event::MapDownloaded { sig, bytes });
                        }
                        Ok(())
                    }
                    Err(e) => {
                        log::info!("carte {} : {e} ; prise au relais", crypto::hex(&sig[..6]));
                        if show {
                            self.download_from_relay(sig)
                        } else {
                            Ok(())
                        }
                    }
                }
            }
            Cmd::KeepMaps => {
                let Some(p) = crate::cartes::get() else {
                    return Ok(());
                };
                if self.relay_level < proto::MAP_SOURCES_LEVEL || !self.map_jobs.is_empty() {
                    return Ok(());
                }
                match self.request(&Request::MapsToKeep { room: p.room() })? {
                    Response::MapsToKeep { list } => {
                        let list: Vec<proto::MapSource> = list
                            .into_iter()
                            .filter(|s| !s.nodes.is_empty() && s.map.size <= proto::MAP_MAX)
                            .collect();
                        if !list.is_empty() {
                            log::info!("cartes : {} à garder pour les autres", list.len());
                            self.fetch_in_background(list, false);
                        }
                        Ok(())
                    }
                    Response::Error { .. } => Ok(()),
                    r => self.unexpected(r),
                }
            }
            Cmd::Caps(caps) => match self.request(&Request::Caps { caps })? {
                Response::Done => Ok(()),
                r => self.unexpected(r),
            },
            Cmd::Leave => match self.request(&Request::Leave)? {
                Response::Left => {
                    self.emit(Event::Left);
                    Ok(())
                }
                r => self.unexpected(r),
            },
            Cmd::Logout => {
                self.chan = None;
                self.emit(Event::LoggedOut);
                Ok(())
            }
        }
    }

    /// Envoi sans réponse attendue.
    /// (v325) Clé du monde de construction où l'on entre (rien en FPS).
    fn emit_world(&self, world: String) {
        if !world.is_empty() {
            self.emit(Event::World(world));
        }
    }

    /// Une carte prise au relais seul, morceau par morceau (`Request::MapGet`). D'un relais
    /// qui la garde en écriture compacte : telle qu'il la garde (`Request::MapGetPacked`).
    fn download_from_relay(&mut self, sig: [u8; 32]) -> Result<()> {
        let packed = self.relay_level >= proto::MAP_PACKED_LEVEL;
        let mut bytes = Vec::new();
        let mut size: Option<u64> = None;
        let mut restarts = 0;
        loop {
            let offset = bytes.len() as u64;
            let req = if packed {
                Request::MapGetPacked { sig, offset }
            } else {
                Request::MapGet { sig, offset }
            };
            match self.request(&req)? {
                Response::MapPart {
                    total,
                    data,
                    offset,
                    ..
                } if offset == bytes.len() as u64 => {
                    if data.is_empty() || total > crate::proto::MAP_MAX {
                        self.emit(Event::MapFailed(sig, "carte incomplète".into()));
                        return Ok(());
                    }
                    // Le relais vient de réécrire sa copie (en compact) : on reprend du
                    // début, une fois.
                    if size.is_some_and(|s| s != total) {
                        restarts += 1;
                        if restarts > 2 {
                            self.emit(Event::MapFailed(sig, "carte incomplète".into()));
                            return Ok(());
                        }
                        bytes.clear();
                        size = None;
                        continue;
                    }
                    size = Some(total);
                    bytes.extend_from_slice(&data);
                    self.emit(Event::MapProgress(
                        sig,
                        bytes.len() as f32 / total.max(1) as f32,
                        false,
                    ));
                    if bytes.len() as u64 >= total {
                        // La carte d'origine (celle que le jeu installe) et sa signature.
                        let map = crate::compact::canonical(bytes.clone(), proto::MAP_MAX)
                            .filter(|m| crate::game::signature(m) == sig);
                        match map {
                            None => self.emit(Event::MapFailed(sig, "carte altérée".into())),
                            Some(map) => {
                                // (v352) Ce jeu la sert ensuite aux autres, telle qu'il
                                // l'a reçue (la même empreinte que le relais).
                                if let Some(p) = crate::cartes::get() {
                                    p.keep(sig, &bytes);
                                    self.announce_maps();
                                }
                                self.emit(Event::MapDownloaded { sig, bytes: map });
                            }
                        }
                        return Ok(());
                    }
                }
                Response::Error { code, message } => {
                    self.emit(Event::MapFailed(sig, error_text(code, &message)));
                    return Ok(());
                }
                r => return self.unexpected(r),
            }
        }
    }

    /// (v352) Où prendre une carte, si le relais le sait (`Request::MapWhere`) et si ce
    /// programme garde des cartes (`crate::cartes`).
    fn map_sources(&mut self, sig: [u8; 32]) -> Result<Option<proto::MapSource>> {
        if self.relay_level < proto::MAP_SOURCES_LEVEL || crate::cartes::get().is_none() {
            return Ok(None);
        }
        match self.request(&Request::MapWhere { sig })? {
            Response::MapSources { source: Some(s) }
                if s.map.sig == sig && !s.nodes.is_empty() && s.map.size <= proto::MAP_MAX =>
            {
                Ok(Some(s))
            }
            Response::MapSources { .. } | Response::Error { .. } => Ok(None),
            r => self.unexpected(r).map(|_| None),
        }
    }

    /// (v352) Prend ces cartes aux machines qui les ont, une après l'autre, dans un fil à
    /// part : la connexion au relais continue pendant ce temps. Chacune revient ici
    /// (`Cmd::MapFetched`).
    fn fetch_in_background(&mut self, list: Vec<proto::MapSource>, show: bool) {
        let Some(peers) = crate::cartes::get() else {
            return;
        };
        let me = self.maps_back.0.clone();
        let list: Vec<proto::MapSource> = list
            .into_iter()
            .filter(|s| self.map_jobs.insert(s.map.sig))
            .collect();
        let out = self.out.clone();
        let started = std::thread::Builder::new()
            .name("cartes".into())
            .spawn(move || {
                for source in list {
                    let sig = source.map.sig;
                    let got = peers
                        .fetch(&source, &mut |f| {
                            if show {
                                let _ = out.send(Event::MapProgress(sig, f, false));
                            }
                        })
                        .map_err(|e| format!("{e:#}"));
                    if me.send(Cmd::MapFetched { sig, show, got }).is_err() {
                        return;
                    }
                }
            });
        if started.is_err() {
            self.map_jobs.clear();
        }
    }

    /// (v352) Dit au relais les cartes que ce programme garde et sert (et celles qu'il n'a
    /// plus), s'il sait quoi en faire.
    fn announce_maps(&mut self) {
        if self.relay_level < proto::MAP_SOURCES_LEVEL || self.chan.is_none() {
            return;
        }
        let Some(p) = crate::cartes::get() else {
            return;
        };
        let (node, held, mut gone) = (p.node(), p.held(), p.gone());
        if held.is_empty() && gone.is_empty() {
            return;
        }
        for part in held.chunks(proto::MAP_HAVE_PART) {
            let _ = self.oneway(&Request::MapHave {
                node,
                maps: part.to_vec(),
                gone: std::mem::take(&mut gone),
            });
        }
        if !gone.is_empty() {
            let _ = self.oneway(&Request::MapHave {
                node,
                maps: Vec::new(),
                gone,
            });
        }
    }

    /// (v505) Dit au relais la famille de ce jeu, s'il la connaît (sans réponse).
    fn dire_famille(&mut self) {
        if self.famille != 0 && self.relay_level >= proto::FAMILLE_LEVEL && self.chan.is_some() {
            let famille = self.famille;
            let _ = self.oneway(&Request::Famille { famille });
        }
    }

    fn oneway(&mut self, req: &Request) -> Result<()> {
        self.chan
            .as_mut()
            .ok_or_else(|| anyhow!("pas connecté"))?
            .send(req)
    }

    /// Reprise (ou retour après `Doze`) : signe le défi avec la clé du compte ; entré, la
    /// partie continue par cette connexion (`TakenOver`).
    fn prove_takeover(
        &mut self,
        cert: crate::sovereign::Cert,
        key: ed25519_dalek::SigningKey,
        challenge: [u8; 32],
    ) -> Result<()> {
        use ed25519_dalek::Signer;
        let signature = key.sign(&challenge).to_bytes().to_vec();
        match self.request(&Request::TakeoverProve { signature })? {
            Response::Joined {
                room,
                host,
                map,
                map_sig,
                world,
                terrain: _,
            } => {
                self.pseudo = cert.pseudo.clone();
                self.emit_world(world);
                self.emit(Event::Identity(key));
                if let Some(c) = &self.chan {
                    self.emit(Event::Link(c.pusher()));
                }
                self.emit(Event::LoggedIn {
                    pseudo: cert.pseudo,
                    fingerprint: String::new(),
                    totp: false,
                });
                let _ = (map, map_sig);
                self.emit(Event::TakenOver { room, host });
                Ok(())
            }
            r => self.unexpected(r),
        }
    }

    /// (v240) Clés d'accès du compte reçues.
    fn passkeys_answer(&mut self, r: Response) -> Result<()> {
        match r {
            Response::Passkeys { list } => {
                self.emit(Event::Passkeys(list));
                Ok(())
            }
            r => self.unexpected(r),
        }
    }

    /// Liste d'amis reçue : `Event::Friends`, puis `Event::FriendInfo` (où ils sont, demandes).
    fn friends_answer(&mut self, r: Response) -> Result<()> {
        match r {
            Response::Friends {
                list,
                online,
                places,
                requests,
                invites,
            } => {
                let both = list
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| (p, online.get(i).copied().unwrap_or(false)))
                    .collect();
                self.emit(Event::Friends(both));
                self.emit(Event::FriendInfo {
                    places,
                    requests,
                    invites,
                });
                Ok(())
            }
            r => self.unexpected(r),
        }
    }

    /// (Dépôt) Signe, scelle et range un objet chez le relais, qui le posera aussi dehors.
    /// Rien si le relais ne tient pas de dépôt, ou si aucun compte n'est connecté.
    #[allow(clippy::too_many_arguments)]
    fn depot_range(
        &mut self,
        genre: u8,
        adresse: [u8; 32],
        cle: [u8; 32],
        secret_nostr: &[u8],
        corps: Vec<u8>,
    ) -> Result<()> {
        use sha2::{Digest, Sha256};
        if self.relay_level < proto::DEPOT_LEVEL {
            return Ok(());
        }
        let Some(id) = self.identity.clone() else {
            return Ok(());
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let g = genre as usize % self.depot_serie.len();
        let serie = now.max(self.depot_serie[g] + 1);
        self.depot_serie[g] = serie;
        let expire = serie + crate::depot::VIE_MAX_S;
        // Marque du contenu : la même tant que le contenu ne change pas, illisible sans la clé.
        let mut h = Sha256::new();
        h.update(cle);
        h.update(&corps);
        let marque: [u8; 8] = h.finalize()[..8].try_into().expect("8 octets");
        let scelle = crate::depot::sceller(&cle, &id, genre, serie, expire, corps)
            .ok_or_else(|| anyhow!("objet trop gros pour le dépôt"))?;
        let ev = crate::depot::evenement(
            &crate::depot::cle_nostr(genre, secret_nostr),
            &adresse,
            &scelle,
            serie,
            expire,
        );
        let evenement = serde_json::to_string(&ev)?;
        match self.request(&Request::DepotPut { evenement, marque })? {
            Response::Done => Ok(()),
            r => self.unexpected(r),
        }
    }

    /// (Dépôt) La liste des comptes à qui `owner` a donné le droit de certifier (clé publique
    /// et pseudo), telle qu'il l'a signée ; vide s'il n'en a rangé aucune.
    fn depot_droits(&mut self, owner: &[u8; 32]) -> Vec<([u8; 32], String)> {
        use crate::depot as d;
        let adresse = d::adresse(d::DROITS, owner);
        let cle = d::cle(d::DROITS, owner);
        let Ok(Response::Depot { evenements }) = self.request(&Request::DepotGet { adresse }) else {
            return Vec::new();
        };
        evenements
            .iter()
            .find_map(|e| {
                let ev: crate::nostr::Event = serde_json::from_str(e).ok()?;
                let f = d::ouvrir(&cle, &d::colis(&ev)?.scelle).ok()?;
                (f.auteur == *owner && f.genre == d::DROITS)
                    .then(|| postcard::from_bytes::<Vec<([u8; 32], String)>>(&f.corps).ok())
                    .flatten()
            })
            .unwrap_or_default()
    }

    /// (v442) La liste des cartes FPS que `qui` certifie (signature et nom), telle qu'il l'a
    /// signée et rangée au dépôt (`depot::CERTIFS`) ; `None` : le relais n'en garde aucune.
    fn depot_certifs(&mut self, qui: &[u8; 32]) -> Option<Vec<([u8; 32], String)>> {
        use crate::depot as d;
        let adresse = d::adresse(d::CERTIFS, qui);
        let Ok(Response::Depot { evenements }) = self.request(&Request::DepotGet { adresse }) else {
            return None;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        d::certifs_lues(qui, now, evenements.iter().map(String::as_str)).map(|(_, l)| l)
    }

    /// (v442) Met à jour la liste signée des cartes que ce compte certifie, et la range au dépôt
    /// (`depot::CERTIFS`) si elle change : `change`, la carte qu'il vient de certifier (ou de ne
    /// plus certifier) ; `adopte`, les cartes que ce relais dit certifiées y entrent aussi
    /// (celles d'avant cette liste ; seulement sur le relais de son PC). Rend combien elle en a
    /// si elle a été rangée.
    fn certifs_sync(&mut self, change: Option<([u8; 32], bool)>, adopte: bool) -> Result<Option<usize>> {
        use crate::depot as d;
        let Some(id) = self.identity.clone().filter(|_| self.logged) else {
            return Ok(None);
        };
        if self.relay_level < proto::DEPOT_LEVEL {
            return Ok(None);
        }
        let me = id.verifying_key().to_bytes();
        let avant = self.depot_certifs(&me);
        let mut liste = avant.clone().unwrap_or_default();
        // Les noms, et ce que ce relais dit certifié.
        let cartes = match self.request(&Request::Maps)? {
            Response::Maps { list } => list,
            _ => Vec::new(),
        };
        if adopte {
            for m in cartes.iter().filter(|m| m.certified && m.stored) {
                if !liste.iter().any(|(s, _)| *s == m.sig) {
                    liste.push((m.sig, m.name.clone()));
                }
            }
        }
        if let Some((sig, on)) = change {
            liste.retain(|(s, _)| *s != sig);
            if on {
                let nom = cartes.iter().find(|m| m.sig == sig).map_or_else(String::new, |m| m.name.clone());
                liste.push((sig, nom));
            }
        }
        // Au plus tant de cartes (les dernières certifiées restent).
        if liste.len() > d::CERTIFS_MAX {
            let trop = liste.len() - d::CERTIFS_MAX;
            liste.drain(..trop);
        }
        if avant.as_ref() == Some(&liste) || (avant.is_none() && liste.is_empty()) {
            return Ok(None);
        }
        let n = liste.len();
        self.depot_range(
            d::CERTIFS,
            d::adresse(d::CERTIFS, &me),
            d::cle(d::CERTIFS, &me),
            &id.to_bytes(),
            postcard::to_allocvec(&liste)?,
        )?;
        log::info!("cartes certifiées : liste signée rangée au dépôt ({n} carte(s))");
        Ok(Some(n))
    }

    /// (Dépôt) Le skin du compte (vide : il n'en a plus), lisible par qui connaît sa clé
    /// publique, signé par lui.
    fn depot_skin(&mut self, png: &[u8]) -> Result<()> {
        let Some(id) = self.identity.clone() else {
            return Ok(());
        };
        let pk = id.verifying_key().to_bytes();
        self.depot_range(
            crate::depot::SKIN,
            crate::depot::adresse(crate::depot::SKIN, &pk),
            crate::depot::cle(crate::depot::SKIN, &pk),
            &id.to_bytes(),
            png.to_vec(),
        )
    }

    /// (Dépôt) Efface du dépôt (ici et dehors) l'objet de ce genre que ce compte a rangé à
    /// cette adresse : la demande d'effacement est signée par la même clé que l'objet.
    fn depot_oublie(&mut self, genre: u8, adresse: [u8; 32]) {
        let Some(id) = self.identity.clone() else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let del = crate::nostr::deletion(&crate::depot::cle_nostr(genre, &id.to_bytes()), now, &[crypto::hex(&adresse)]);
        let effacement = serde_json::to_string(&del).unwrap_or_default();
        if let Err(e) = self.request(&Request::DepotForget { adresse, effacement }) {
            log::warn!("dépôt : objet pas effacé ({e:#})");
        }
    }

    /// (v522) `login`, et la double authentification apportée si la copie du compte sur ce relais
    /// ne l'a pas (`double_apporte`).
    fn login_double(
        &mut self,
        pseudo: &str,
        keys: &crypto::Keys,
        totp: Option<u32>,
        device: Option<[u8; 32]>,
        backup: Option<&[u8]>,
        local: Option<&MoveHome>,
    ) -> Result<()> {
        match self.login(pseudo, keys, totp, device) {
            Err(e) => match e.downcast_ref::<DoubleAilleurs>().map(|d| d.0) {
                Some(empreinte) => self.double_apporte(pseudo, keys, totp, backup, local, empreinte),
                None => Err(e),
            },
            ok => ok,
        }
    }

    /// (v522) La copie du compte sur ce relais n'a pas sa double authentification : son secret
    /// (celui que garde le relais de ce PC, ou celui que le compte a rangé au dépôt, qu'ouvre le
    /// coffre gardé sur ce PC) lui est apporté avec un code (`Request::TotpBring`), demandé
    /// d'abord. Aucun : rien n'entre, et le joueur sait pourquoi.
    fn double_apporte(
        &mut self,
        pseudo: &str,
        keys: &crypto::Keys,
        code: Option<u32>,
        backup: Option<&[u8]>,
        local: Option<&MoveHome>,
        empreinte: [u8; 32],
    ) -> Result<()> {
        let Some((secret, devices)) = self.double_secret_trouve(keys, backup, local, &empreinte) else {
            log::info!(
                "relais « {} » : la double authentification du compte est à lui apporter, et ce jeu ne la connaît pas",
                self.relay_name
            );
            return Err(anyhow::Error::new(DoubleAilleurs(empreinte)));
        };
        let Some(code) = code else {
            self.move_home = local.cloned();
            self.emit(Event::NeedTotp);
            return Ok(());
        };
        self.emit(Event::Progress("Double authentification apportée à ce relais…"));
        let hw = crate::hw::fingerprints_for(&self.relay_pub);
        let r = self.request(&Request::TotpBring {
            pseudo: pseudo.to_string(),
            auth: keys.auth,
            hw,
            totp: secret.clone(),
            code,
            devices,
        })?;
        if matches!(r, Response::Vault { .. }) {
            log::info!(
                "double authentification du compte apportée au relais « {} »",
                self.relay_name
            );
            self.double_connu = Some(secret);
        }
        self.entre(pseudo, keys, r)
    }

    /// (v522) Le secret de la double authentification du compte dont l'empreinte est
    /// `empreinte` (et ses appareils de confiance, s'il vient du relais de ce PC) : d'abord le
    /// relais de ce PC, puis le dépôt (l'objet `DOUBLE_SECRET`, sous une adresse tirée de la clé
    /// du compte : il faut le coffre gardé sur ce PC). Le relais en cherche dehors ce qu'il n'a
    /// pas : redemandé quelques fois.
    fn double_secret_trouve(
        &mut self,
        keys: &crypto::Keys,
        backup: Option<&[u8]>,
        local: Option<&MoveHome>,
        empreinte: &[u8; 32],
    ) -> Option<(Vec<u8>, Vec<[u8; 32]>)> {
        use crate::depot as d;
        let id = backup.and_then(|v| crypto::open_identity(keys, v).ok());
        let pk = id.as_ref().map(|i| i.verifying_key().to_bytes());
        if let Some(h) = local {
            if pk.is_none_or(|pk| d::double_empreinte(&pk, &h.totp) == *empreinte) {
                return Some((h.totp.clone(), h.devices.clone()));
            }
        }
        let (id, pk) = (id?, pk?);
        if self.relay_level < proto::DEPOT_LEVEL {
            return None;
        }
        let sujet = d::double_secret_sujet(&id.to_bytes());
        let adresse = d::adresse(d::DOUBLE_SECRET, &sujet);
        self.emit(Event::Progress("Recherche de ta double authentification au dépôt…"));
        // (Le fil du dépôt du relais va dehors toutes les cinq secondes : vingt au plus.)
        for essai in 0..10 {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            if let Ok(Response::Depot { evenements }) = self.request(&Request::DepotGet { adresse }) {
                let lu = d::double_secret_lu(&pk, &sujet, now, evenements.iter().map(String::as_str));
                if let Some(s) = lu.filter(|s| d::double_empreinte(&pk, &s.secret) == *empreinte) {
                    return Some((s.secret, Vec::new()));
                }
            }
            if essai < 9 {
                std::thread::sleep(Duration::from_secs(2));
            }
        }
        None
    }

    /// (v522) Range au dépôt l'avis de double authentification de ce compte (allumée : avec
    /// l'empreinte de `secret` ; retirée), et son secret pour ses autres appareils (effacé quand
    /// elle est retirée).
    fn double_pose(&mut self, id: &ed25519_dalek::SigningKey, on: bool, secret: Option<&[u8]>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.double_range(id, on, now, secret);
    }

    fn double_range(&mut self, id: &ed25519_dalek::SigningKey, on: bool, depuis: u64, secret: Option<&[u8]>) {
        use crate::depot as d;
        let pk = id.verifying_key().to_bytes();
        let empreinte = match (on, secret) {
            (true, Some(s)) => d::double_empreinte(&pk, s),
            (true, None) => return,
            (false, _) => [0; 32],
        };
        let Ok(corps) = postcard::to_allocvec(&d::Double { on, depuis, empreinte }) else {
            return;
        };
        // (Son secret, lui, suit quoi qu'il arrive à l'avis : rangé, ou effacé.)
        if let Err(e) = self.depot_range(d::DOUBLE, d::adresse(d::DOUBLE, &pk), d::cle(d::DOUBLE, &pk), &id.to_bytes(), corps) {
            log::warn!("avis de double authentification pas rangé au dépôt : {e:#}");
        }
        let sujet = d::double_secret_sujet(&id.to_bytes());
        match secret.filter(|_| on) {
            Some(s) => {
                let corps = postcard::to_allocvec(&d::SecretDouble { secret: s.to_vec(), depuis }).unwrap_or_default();
                let (adresse, cle) = (d::adresse(d::DOUBLE_SECRET, &sujet), d::cle(d::DOUBLE_SECRET, &sujet));
                if let Err(e) = self.depot_range(d::DOUBLE_SECRET, adresse, cle, &id.to_bytes(), corps) {
                    log::warn!("secret de la double authentification pas rangé au dépôt : {e:#}");
                }
            }
            None => self.depot_oublie(d::DOUBLE_SECRET, d::adresse(d::DOUBLE_SECRET, &sujet)),
        }
        self.double_fait = Some((on, empreinte));
        log::info!(
            "avis de double authentification rangé au dépôt : {}",
            if on { "allumée" } else { "retirée" }
        );
    }

    /// (v522) Après la connexion d'un compte qui a sa double authentification sur ce relais, et
    /// dont ce jeu connaît le secret (`double_connu`) : son avis au dépôt, s'il n'y en a pas (un
    /// compte qui l'avait avant la v522), ou à rafraîchir (le même, vieux d'un mois ; son secret
    /// s'il manque). Jamais par-dessus un autre avis (refaite ailleurs avec un autre secret, ou
    /// retirée) : celui-là compte. Une fois par lancement.
    fn double_entretien(&mut self) {
        use crate::depot as d;
        let (Some(secret), Some(id)) = (self.double_connu.clone(), self.identity.clone().filter(|_| self.logged)) else {
            return;
        };
        if self.relay_level < proto::DEPOT_LEVEL {
            return;
        }
        let pk = id.verifying_key().to_bytes();
        let empreinte = d::double_empreinte(&pk, &secret);
        if self.double_fait == Some((true, empreinte)) {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // (Le relais vient de le chercher, à la connexion : il le garde.)
        let lu = match self.request(&Request::DepotGet { adresse: d::adresse(d::DOUBLE, &pk) }) {
            Ok(Response::Depot { evenements }) => d::double_lu(&pk, now, evenements.iter().map(String::as_str)),
            _ => return,
        };
        match lu {
            None => self.double_range(&id, true, now, Some(&secret)),
            Some((serie, a)) if a.on && a.empreinte == empreinte => {
                let sujet = d::double_secret_sujet(&id.to_bytes());
                let manque = match self.request(&Request::DepotGet { adresse: d::adresse(d::DOUBLE_SECRET, &sujet) }) {
                    Ok(Response::Depot { evenements }) => d::double_secret_lu(&pk, &sujet, now, evenements.iter().map(String::as_str))
                        .is_none_or(|s| s.secret != secret),
                    _ => false,
                };
                if manque || now.saturating_sub(serie) > 30 * 86_400 {
                    self.double_range(&id, true, a.depuis, Some(&secret));
                } else {
                    self.double_fait = Some((true, empreinte));
                }
            }
            Some((_, a)) => {
                log::info!(
                    "avis de double authentification au dépôt : {} ; pas remplacé par celui de ce PC",
                    if a.on { "un autre secret" } else { "retirée" }
                );
                self.double_fait = Some((true, empreinte));
            }
        }
    }

    /// (Secours) Nouvelle clé de secours : la sauvegarde de secours (pseudo et clé du compte)
    /// est rangée au dépôt sous l'adresse et la clé qu'on tire de la clé de secours, puis le
    /// relais apprend la clé publique qu'on en tire ; la sauvegarde d'avant est effacée.
    fn recovery_new(&mut self, code: Option<u32>) -> Result<()> {
        let Some(id) = self.identity.clone().filter(|_| self.logged) else {
            return Err(anyhow!("Connecte-toi d'abord."));
        };
        if self.relay_level < proto::DEPOT_LEVEL {
            return Err(anyhow!(
                "Ce relais (« {} ») ne connaît pas encore les clés de secours.",
                self.relay_name
            ));
        }
        let k = crate::secours::Secours::nouvelle();
        let corps = postcard::to_allocvec(&crate::secours::Sauvegarde {
            pseudo: self.pseudo.clone(),
            graine: id.to_bytes(),
        })?;
        let adresse = k.adresse();
        self.depot_range(crate::depot::SECOURS, adresse, k.cle(), &id.to_bytes(), corps)?;
        let key = k.signature().verifying_key().to_bytes();
        let before = match self.request(&Request::RecoverySet { key, adresse, code }) {
            Ok(Response::Recovery { before }) => before,
            Ok(r) => {
                self.depot_oublie(crate::depot::SECOURS, adresse);
                return self.unexpected(r);
            }
            Err(e) => {
                self.depot_oublie(crate::depot::SECOURS, adresse);
                return Err(e);
            }
        };
        if let Some(b) = before.filter(|b| *b != adresse) {
            self.depot_oublie(crate::depot::SECOURS, b);
        }
        log::info!("nouvelle clé de secours pour le compte « {} »", self.pseudo);
        self.emit(Event::RecoveryKey(Secret(k.texte())));
        Ok(())
    }

    /// (Secours) La sauvegarde de secours que cette clé ouvre, par ce relais (qui va la
    /// chercher dehors s'il ne l'a pas : on redemande pendant une dizaine de secondes). La
    /// plus récente, si elle est bien signée par la clé qu'elle contient.
    fn secours_cherche(&mut self, k: &crate::secours::Secours) -> Option<crate::secours::Sauvegarde> {
        let (adresse, cle) = (k.adresse(), k.cle());
        for essai in 0..6 {
            let Ok(Response::Depot { evenements }) = self.request(&Request::DepotGet { adresse }) else {
                return None;
            };
            let mut best: Option<(u64, crate::secours::Sauvegarde)> = None;
            for e in &evenements {
                let Ok(ev) = serde_json::from_str::<crate::nostr::Event>(e) else {
                    continue;
                };
                let Some(f) = crate::depot::colis(&ev).and_then(|c| crate::depot::ouvrir(&cle, &c.scelle).ok()) else {
                    continue;
                };
                let Ok(s) = postcard::from_bytes::<crate::secours::Sauvegarde>(&f.corps) else {
                    continue;
                };
                let pk = ed25519_dalek::SigningKey::from_bytes(&s.graine).verifying_key().to_bytes();
                if f.genre == crate::depot::SECOURS && pk == f.auteur && best.as_ref().is_none_or(|b| f.serie > b.0) {
                    best = Some((f.serie, s));
                }
            }
            if let Some((_, s)) = best {
                return Some(s);
            }
            if essai == 0 {
                self.emit(Event::Progress("Recherche de la sauvegarde de secours…"));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        None
    }

    /// (Secours) Retrouver son compte avec sa clé de secours : sa sauvegarde donne son pseudo
    /// et sa clé. Sur un relais qui ne le connaît pas, il y est inscrit avec cette clé et ce
    /// mot de passe ; sur un relais qui le connaît et sait sa clé de secours, il y prend ce
    /// mot de passe (`Request::AccountRecover`). Puis connexion.
    fn recover(&mut self, key: &str, password: &str) -> Result<()> {
        let Some(k) = crate::secours::Secours::lire(key) else {
            return Err(anyhow!("Clé de secours illisible : il faut ses 24 signes (six groupes de quatre)."));
        };
        if !proto::valid_password(password) {
            return Err(anyhow!(error_text(ErrorCode::BadPassword, "")));
        }
        self.chan = None;
        self.connect()?;
        // (Le niveau du relais arrive avec son bonjour : un aller-retour pour le lire.)
        let _ = self.request(&Request::Ping);
        if self.relay_level < proto::DEPOT_LEVEL {
            return Err(anyhow!(
                "Ce relais (« {} ») ne connaît pas encore les clés de secours.",
                self.relay_name
            ));
        }
        let Some(s) = self.secours_cherche(&k) else {
            return Err(anyhow!(
                "Aucune sauvegarde trouvée pour cette clé de secours. Une clé remplacée par une \
                 nouvelle ne sert plus."
            ));
        };
        let id = ed25519_dalek::SigningKey::from_bytes(&s.graine);
        let pubkey = id.verifying_key().to_bytes();
        self.emit(Event::Progress("Création des clés du compte…"));
        let keys = crypto::derive(&s.pseudo, password)?;
        let vault = crypto::seal_identity(&keys, &id);
        let reset = match self.request(&Request::Whois { pseudo: s.pseudo.clone() })? {
            Response::Whois { pubkey: None } => {
                self.emit(Event::Progress("Preuve de travail…"));
                let pow = crypto::pow_solve(&s.pseudo, &pubkey, self.pow_bits);
                match self.request(&Request::Register {
                    pseudo: s.pseudo.clone(),
                    pubkey,
                    auth: keys.auth,
                    vault,
                    pow,
                })? {
                    Response::Registered { .. } => false,
                    r => return self.unexpected(r),
                }
            }
            Response::Whois { pubkey: Some(pk) } if pk == pubkey => {
                use ed25519_dalek::Signer;
                let when = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs());
                let signed = proto::recovery_signed(&self.relay_pub, &s.pseudo, &keys.auth, &vault, when);
                let proof = k.signature().sign(&signed).to_bytes().to_vec();
                match self.request(&Request::AccountRecover {
                    pseudo: s.pseudo.clone(),
                    auth: keys.auth,
                    vault,
                    when,
                    proof,
                })? {
                    Response::Recovered => true,
                    r => return self.unexpected(r),
                }
            }
            Response::Whois { .. } => {
                return Err(anyhow!(
                    "Sur ce relais, le pseudo « {} » est à un autre compte : ta clé de secours ne \
                     peut pas t'y connecter.",
                    s.pseudo
                ))
            }
            r => return self.unexpected(r),
        };
        log::info!(
            "compte « {} » retrouvé par sa clé de secours sur le relais « {} »",
            s.pseudo,
            self.relay_name
        );
        self.emit(Event::Recovered {
            pseudo: s.pseudo.clone(),
            reset,
        });
        // (v522) Sa double authentification est retirée : l'avis « retirée » est rangé ici avant
        // d'entrer (un relais qui ne connaissait pas le compte, et lit l'avis d'avant, ne le
        // laisserait pas entrer sans elle), puis de nouveau une fois connecté.
        self.double_connu = None;
        self.double_off = true;
        if self.relay_level >= proto::DOUBLE_LEVEL {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let retiree = crate::depot::Double { on: false, depuis: now, empreinte: [0; 32] };
            // (L'avis rangé une fois connecté vient après celui-ci : une version plus haute.)
            let g = crate::depot::DOUBLE as usize % self.depot_serie.len();
            self.depot_serie[g] = self.depot_serie[g].max(now);
            if let Some(evenement) = double_evenement(&id, &retiree, now) {
                match self.request(&Request::DoubleAvis {
                    pseudo: s.pseudo.clone(),
                    evenement,
                }) {
                    Ok(Response::Done) => {}
                    r => log::warn!("avis « double authentification retirée » pas rangé : {r:?}"),
                }
            }
        }
        self.login(&s.pseudo, &keys, None, None)
    }

    fn unexpected(&self, r: Response) -> Result<()> {
        match r {
            Response::Error { code, message } => Err(anyhow!(error_text(code, &message))),
            r => Err(anyhow!("réponse inattendue : {r:?}")),
        }
    }

    fn login(
        &mut self,
        pseudo: &str,
        keys: &crypto::Keys,
        totp: Option<u32>,
        device: Option<[u8; 32]>,
    ) -> Result<()> {
        self.welcome_totp = None;
        let hw = crate::hw::fingerprints_for(&self.relay_pub);
        let r = self.request(&Request::Login {
            pseudo: pseudo.to_string(),
            auth: keys.auth,
            totp,
            hw,
            device,
        })?;
        self.entre(pseudo, keys, r)
    }

    /// La réponse du relais à une demande de connexion (`Login`, (v522) `TotpBring`) : le coffre
    /// ouvert, le défi signé, le compte connecté.
    fn entre(&mut self, pseudo: &str, keys: &crypto::Keys, r: Response) -> Result<()> {
        let (vault, challenge) = match r {
            Response::Vault {
                vault,
                challenge,
                device,
            } => {
                if let Some(token) = device {
                    self.emit(Event::DeviceTrusted {
                        pseudo: pseudo.to_string(),
                        token,
                    });
                }
                (vault, challenge)
            }
            Response::NeedTotp => {
                self.emit(Event::NeedTotp);
                return Ok(());
            }
            // (v522) La copie du compte sur ce relais n'a pas sa double authentification : elle
            // est à apporter (`double_apporte`).
            Response::Error {
                code: ErrorCode::TotpElsewhere,
                message,
            } => {
                let e = crypto::unhex(&message).and_then(|v| v.try_into().ok()).unwrap_or([0; 32]);
                return Err(anyhow::Error::new(DoubleAilleurs(e)));
            }
            r => return self.unexpected(r),
        };
        let id = crypto::open_identity(keys, &vault)?;
        let signature = id.sign(&challenge).to_bytes().to_vec();
        self.emit(Event::AccountBackup {
            pseudo: pseudo.to_string(),
            vault: vault.clone(),
        });
        match self.request(&Request::Prove { signature })? {
            Response::Welcome { pseudo, totp } => {
                self.pseudo = pseudo.clone();
                self.welcome_totp = Some(totp);
                self.identity = Some(id.clone());
                self.logged = true;
                self.emit(Event::Identity(id.clone()));
                if let Some(c) = &self.chan {
                    self.emit(Event::Link(c.pusher()));
                }
                if let Some(t) = self.login_at.take() {
                    log::info!(
                        "compte « {pseudo} » connecté au relais « {} », {:.2} s après la demande",
                        self.relay_name,
                        t.elapsed().as_secs_f32()
                    );
                }
                self.emit(Event::LoggedIn {
                    pseudo,
                    fingerprint: crypto::fingerprint(&id.verifying_key().to_bytes()),
                    totp,
                });
                // (v522) L'avis de sa double authentification au dépôt : rangé s'il n'y est pas,
                // « retirée » après un compte retrouvé par sa clé de secours.
                if totp {
                    self.double_entretien();
                } else if std::mem::take(&mut self.double_off) {
                    if let Some(id) = self.identity.clone() {
                        self.double_pose(&id, false, None);
                    }
                }
                Ok(())
            }
            r => self.unexpected(r),
        }
    }
}

#[cfg(test)]
mod late_tests {
    use super::*;

    /// (v344) Une requête restée sans réponse dans le délai : sa réponse, quand elle arrive
    /// enfin, n'est plus prise pour celle de la requête suivante (avant, tout restait
    /// décalé d'une réponse : 26 novembre, 02:58). Ce qu'elle dit d'elle-même arrive quand
    /// même au jeu.
    #[test]
    fn a_reply_that_comes_after_its_timeout_is_set_aside() {
        let (tx, rx) = channel();
        let mut w = Worker::new("essai".into(), None, tx);
        assert!(!w.late_pending());
        w.late.push_back(Instant::now());
        w.late.push_back(Instant::now());
        assert!(w.late_pending());
        w.late_reply(Response::Skin {
            pseudo: "pnj4002".into(),
            png: Vec::new(),
        });
        assert!(w.late_pending(), "une autre attendue");
        w.late_reply(Response::ServerAdmin {
            text: "Téléporté.".into(),
        });
        assert!(!w.late_pending());
        let got: Vec<Event> = rx.try_iter().collect();
        assert!(matches!(&got[0], Event::Skin { pseudo, .. } if pseudo == "pnj4002"));
        assert!(matches!(&got[1], Event::ServerAdmin(t) if t == "Téléporté."));
        // Trop vieille : plus attendue (la réponse suivante est bien celle de sa requête).
        w.late
            .push_back(Instant::now() - LATE_KEEP - Duration::from_secs(1));
        assert!(!w.late_pending());
        let src = include_str!("client.rs");
        let req = &src[src
            .find("    fn request(&mut self, req: &Request)")
            .unwrap()..];
        let req = &req[..req.find("\n    }\n").unwrap()];
        let timeout = req.find("self.late.push_back(Instant::now())").unwrap();
        assert!(timeout < req.find("le relais ne répond pas").unwrap());
        let late = req
            .find("if self.late_pending() => self.late_reply(r)")
            .unwrap();
        assert!(late < req.find("Some(Incoming::Msg(r)) => return Ok(r)").unwrap());
        assert!(src
            .contains("Ok(Some(r)) if !r.is_push() && self.late_pending() => self.late_reply(r)"));
        let connect = &src[src.find("    fn connect_once(&mut self)").unwrap()..];
        assert!(connect[..connect.find("\n    }\n").unwrap()].contains("self.late.clear()"));
    }
}

#[cfg(test)]
mod unreadable_tests {
    use super::*;

    /// (v344) « Found a bool that wasn't 0 or 1 » (26 novembre, 02:38) : la liste des cartes
    /// d'un relais d'une version d'avant, que ce jeu lisait avec un champ de plus. Le jeu dit
    /// maintenant ce que c'est ; et un message poussé illisible ne coupe plus la connexion.
    #[test]
    fn an_unreadable_relay_message_says_the_versions_differ() {
        let e: anyhow::Error = match postcard::from_bytes::<proto::Response>(&[0xff; 4]) {
            Err(e) => e.into(),
            Ok(_) => unreachable!(),
        };
        assert!(unreadable(&e));
        assert!(unreadable(&e.context("en lisant la réponse")));
        assert!(!unreadable(&anyhow!("connexion fermée")));
        assert!(UNREADABLE.contains("pas la même version"));
        let src = include_str!("client.rs");
        assert!(src.contains("Err(e) if unreadable(&e) => {"));
    }
}

#[cfg(test)]
mod silence_tests {
    use super::*;

    /// (v314) Un relais est tenu pour perdu après dix secondes sans rien recevoir, pourvu
    /// qu'un ping parti depuis soit resté trois secondes sans réponse : ni un relais
    /// simplement calme, ni un jeu qui sort de veille ne le perdent.
    #[test]
    fn a_relay_is_lost_after_ten_silent_seconds_and_an_unanswered_ping() {
        let s = Duration::from_secs;
        assert!(!silent(s(9), true, s(4)), "pas encore dix secondes");
        assert!(silent(s(11), true, s(4)));
        assert!(
            !silent(s(11), false, s(4)),
            "aucun ping depuis : sortie de veille"
        );
        assert!(!silent(s(40), true, s(1)), "le ping vient de partir");
        assert!(silent(s(40), true, s(4)));
    }
}
